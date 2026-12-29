"""Process tree accounting: proportional set size from smaps_rollup and reaping for CPU time.

Also runs standalone as a privileged sampler (`python3 meter.py ROOT_PID INTERVAL`), because a
sandboxed process that is not dumpable hides its memory map from its own user. It prints one JSON
line when its standard input closes.
"""
import json
import os
import select
import sys


def process_table():
    table = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open("/proc/%s/stat" % name, "rb") as f:
                data = f.read()
        except OSError:
            continue
        fields = data[data.rindex(b")") + 2:].split()
        table[int(name)] = (fields[0], int(fields[1]))
    return table


def descendants(root, table, skip=()):
    children = {}
    for pid, (_, ppid) in table.items():
        children.setdefault(ppid, []).append(pid)
    found, stack = [], [root]
    while stack:
        for pid in children.get(stack.pop(), ()):
            if pid not in skip:
                found.append(pid)
                stack.append(pid)
    return found


def pss_kib(pid):
    """PSS in KiB, 0 for a process that is gone or has no memory left, None if it cannot be read."""
    try:
        with open("/proc/%d/smaps_rollup" % pid, "rb") as f:
            for line in f:
                if line.startswith(b"Pss:"):
                    return int(line.split()[1])
        return 0
    except PermissionError:
        return None
    except OSError:
        return 0


class Peak:
    def __init__(self):
        self.peak_kib = 0
        self.processes = 0
        self.samples = 0
        self.unreadable = 0

    def sample(self, root, skip=()):
        table = process_table()
        total, count = 0, 0
        for pid in descendants(root, table, skip):
            if table[pid][0] == b"Z":
                continue
            value = pss_kib(pid)
            if value is None:
                self.unreadable += 1
                continue
            total += value
            count += 1
        self.samples += 1
        self.peak_kib = max(self.peak_kib, total)
        self.processes = max(self.processes, count)
        return total

    def result(self):
        return {"peak_kib": self.peak_kib, "processes": self.processes,
                "samples": self.samples, "unreadable": self.unreadable}


def main():
    root, interval = int(sys.argv[1]), float(sys.argv[2])
    peak = Peak()
    # The sampler and the sudo process that started it hang below the root: leave them out.
    skip, pid = set(), os.getpid()
    table = process_table()
    while pid in table and pid != root:
        skip.add(pid)
        pid = table[pid][1]
    print("ready", flush=True)
    while True:
        peak.sample(root, skip)
        if select.select([sys.stdin], [], [], interval)[0] and not os.read(0, 4096):
            break
    print(json.dumps(peak.result()), flush=True)


if __name__ == "__main__":
    main()

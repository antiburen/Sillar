"""Markdown tables from the raw records. A cell with any failed repetition shows the failure, not a number."""

TITLES = [("start_picture", "a) Launch to screenshot, small page"),
          ("start_html", "b) Launch to HTML after scripts"),
          ("session", "c) 200 different pages in one session"),
          ("heavy", "d) Heavy page (20,000 elements, grid and flex), launch to screenshot")]
METRICS = [("time", "wall_ms", "launch to exit, ms"), ("time", "output_ms", "launch to complete output, ms"),
           ("time", "pages_ms", "the 200 navigations only, ms"),
           ("time", "cpu_ms", "CPU time, all processes, ms"), ("memory", "pss_mib", "peak PSS, MiB"),
           ("memory", "processes", "most processes at once")]


def quantile(values, q):
    values = sorted(values)
    at = q * (len(values) - 1)
    low = int(at)
    high = min(low + 1, len(values) - 1)
    return values[low] + (values[high] - values[low]) * (at - low)


def number(v):
    return "%.0f" % v if abs(v) >= 100 else "%.1f" % v


def cell(records, phase, key):
    mine = [r for r in records if r["phase"] in (phase, "warmup")]
    failed = [r for r in mine if not r["ok"]]
    if failed:
        return "**failed %d/%d**" % (len(failed), len(mine))
    values = [r[key] for r in mine if r["phase"] == phase and key in r]
    if not values:
        return "—"
    return "**%s** (IQR %s–%s; %s–%s; n=%d)" % (
        number(quantile(values, 0.5)), number(quantile(values, 0.25)), number(quantile(values, 0.75)),
        number(min(values)), number(max(values)), len(values))


def table(head, rows):
    out = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    out += ["| " + " | ".join(row) + " |" for row in rows]
    return "\n".join(out) + "\n"


def render(meta, names, records):
    by = {}
    for r in records:
        by.setdefault((r["test"], r["engine"]), []).append(r)
    measured = [n for n in names if n not in meta["unavailable"]]
    out = ["# Benchmark results\n",
           "Median (interquartile range; minimum–maximum; repetitions). Memory rounds are separate from timed "
           "rounds; peak memory is the sum of PSS over every process of the engine.\n",
           "Host: %s\n" % ", ".join("%s=%s" % kv for kv in meta["host"].items()),
           "Sampler: %s. Busiest the machine was before a round: %.1f%% (limit %.0f%%).\n"
           % (meta["sampler"], 100 * meta["max_busy_seen"], 100 * meta["busy_limit"])]
    for name, why in meta["unavailable"].items():
        out.append("**%s did not run:** `%s`\n" % (name, why.replace("\n", " ")[:300]))
    for test, title in TITLES:
        here = [n for n in measured if (test, n) in by]
        if not here:
            continue
        rows = []
        for phase, key, label in METRICS:
            if any(key in r for n in here for r in by[(test, n)]):
                rows.append([label] + [cell(by[(test, n)], phase, key) for n in here])
        out += ["\n## %s\n" % title, table([""] + here, rows)]
    cases = list(dict.fromkeys(r["test"] for r in records if r["test"].startswith("js:")))
    if cases:
        here = [n for n in names if any((c, n) in by for c in cases)]
        for key, title in (("script_ms", "e) JavaScript, time measured inside the page, ms"),
                           ("wall_ms", "e) JavaScript, launch to exit, ms")):
            rows = [[c[3:]] + [cell(by.get((c, n), []), "time", key) for n in here] for c in cases]
            out += ["\n## %s\n" % title, table(["case"] + here, rows)]
    here = [n for n in names if ("size", n) in by]
    if here:
        def mib(n, key):
            r = by[("size", n)][-1]
            return "%.1f" % (r[key] / 1048576) if r["ok"] and key in r else "—"

        out += ["\n## f) Size on disk, MiB (without the system's shared libraries and fonts)\n",
                table([""] + here, [["installed"] + [mib(n, "installed") for n in here],
                                    ["download"] + [mib(n, "download") for n in here]])]
    feats = [r for r in records if r["test"] == "features"]
    if feats:
        here = [n for n in names if any(r["engine"] == n for r in feats)]
        rows = []
        for key, label in dict.fromkeys((r["key"], r["label"]) for r in feats):
            got = {r["engine"]: r["verdict"] for r in feats if r["key"] == key}
            rows.append([label.replace("<", "`<").replace(">", ">`")]
                        + [got.get(n, "—").replace("|", "/") for n in here])
        out += ["\n## Can / cannot (each checked by a page)\n", table(["feature"] + here, rows)]
    failures = {}
    for r in records:
        if not r["ok"] and "error" in r:
            failures.setdefault((r["test"], r["engine"]), r["error"])
    if failures:
        out.append("\n## First error of every failed cell\n")
        out += ["- %s, %s: `%s`" % (t, n, e.replace("\n", " ").replace("`", "'")[:300])
                for (t, n), e in failures.items()]
    out.append("\n## Commands\n")
    out += ["- `%s`" % c.replace("`", "'") for c in meta["commands"]]
    return "\n".join(out) + "\n"

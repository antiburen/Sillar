# sillar-opfs

The origin private file system (`navigator.storage.getDirectory`, WHATWG File System), on the browser side: the tree of
each partition and origin, its data, quota, locks, the writers of `createWritable` and the synchronous access handles.
A renderer only names what is below its own origin; it never sees a path of the disk.

## Allowed dependencies
`sillar-codec`, `sillar-files`, `sillar-protocol`, `sillar-store`, `sillar-sys` (`pruebas/capas.txt`). Used by the broker only.

## Public interface
- `Hub`: the thread that serves the renderers. `call` takes a `FsCall` of a client with the key the browser decided,
  `replies` gives back what is ready, `retain` and `gone_host` release what a document or a renderer held, `forget`
  and `clear` delete data.
- `Engine`: the same without threads, for tests.

## Security invariants
- The names a page gives only live inside the index: on disk every file has a number of ours.
- The key (partition and origin) comes from the browser; identifiers of writers and access handles are checked against
  the client that opened them.
- A write of `createWritable` goes to a separate file; closing it replaces the old one only when the new one is on disk.
- File contents are stored in 16 KiB records sealed with AES-256-GCM: a random key per file (kept in the sealed
  index), a random nonce on every write, and the file number, record number, generation and length as associated data,
  so records cannot be moved, swapped or cut.
- A synchronous access handle writes in place with a double copy: a record is written to the copy that is not the
  committed one, so a torn write loses at most what was being written and never makes the rest unreadable.
- Each origin's folder is named by a SHA-256 of its partition and origin, and its index says whose it is: neither
  loading nor clearing one origin touches a folder that says it is another's.
- Only files with the exact shape of ours, inside our folder, are ever removed.
- An index that cannot be read is never written over nor deleted (only a data clear removes it). One broken before its
  end is set aside with its data. One with a half-written tail is copied to `index.cola` before the tail is cut, and
  from then on nothing without an entry is removed from that folder.
- The hub thread serves every origin, so it does not wait for what can be long: data files are sparse, the files of a
  new access handle are opened and flushed by another thread, so is the flush before shortening a file, and removed
  files are deleted by another thread.
- Everything is bounded (`Limits`): entries, depth, names, open handles, bytes per origin and free disk space.

## How to test
`cargo test -p sillar-opfs` (on a temporary folder of its own).

## Key files
`src/engine.rs` (operations), `src/sealed.rs` (encrypted records), `src/tree.rs`, `src/disk.rs` (index log),
`src/hub.rs` (thread). `cargo test -p sillar-opfs --release -- --ignored` measures the cost of the encryption.

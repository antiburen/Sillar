# sillar-js-mem

`ThinVec<T>`: a vector that takes one pointer, with its length and capacity in front of the elements. One of the few
crates allowed to use `unsafe` (RULES, rule 3). The objects of the JavaScript engine take 64 bytes; with the 24 bytes of
a standard `Vec` there was no room for properties inside them, and creating any object asked for memory twice.

## Allowed dependencies
None: `#![no_std]` with `alloc`. Layer 0; used by `sillar-js`.

## Public interface
`new`, `with_capacity`, `push`, `truncate`, `clear`, `resize`, `extend_from_slice`, `capacity`, `is_unallocated`,
`Clone`, `Default` and the slice methods through `Deref`.

## Security invariants
- The only state is a pointer that is null or comes from this crate's own allocation, exclusively owned; `len <= cap`
  and the first `len` elements are always initialised.
- Elements are `Copy`: there are no destructors, so no panic can run in the middle of an operation.
- Sizes are computed with checked arithmetic: an impossible capacity panics before asking for memory.
- Every `unsafe` block carries `// SAFETY:`; no caller can cause undefined behavior from safe Rust.

---
status: accepted (built)
---

# Samples reach the audio thread through a copied table and a retired list

Decoding allocates and takes milliseconds, so it happens on the editor's or the host's thread. A decoded `Sample` is an `Arc` placed in the kit's table of 64 slots (`Kit::set_samples`), which bumps a generation counter. The audio thread keeps its own copy of the table. When it sees a new generation it tries the lock (`try_lock`, never waiting) and copies the `Arc`s that changed. Voices hold their own `Arc`.

The danger is dropping the last reference on the audio thread, which frees memory there. So a sample taken off a pad goes onto the kit's **retired** list first, and `Kit::collect` (called by the editor every frame and after every change) drops those nobody else holds. While the audio thread's table or a voice still has it, the count stays above one and it's kept.

## Considered Options

- **A mutex around the table:** the audio thread could wait on a load.
- **A lock-free channel of new samples:** works, but the old samples still need a way back to be freed elsewhere. The retired list does both with no new dependency.
- **`arc-swap`:** swaps one pointer, but 64 slots and the retired list would still be needed.

## Consequences

- `rendering_never_allocates` runs notes, chokes, steals and table syncs under the allocator check. Keep it passing.
- A removed sample stays in memory until its last voice has ended and the editor has redrawn.
- If the lock is busy, the audio thread keeps its old table for that block and tries again on the next.

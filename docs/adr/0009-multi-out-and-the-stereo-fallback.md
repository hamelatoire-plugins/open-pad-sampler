---
status: accepted (built)
---

# Multi-out with a stereo fallback

nice-plug supports auxiliary output ports, so the plugin offers two layouts: **Multi-out** (the main stereo output plus eight stereo aux outputs, named Out 3-4 to Out 17-18) and plain **Stereo**. Each pad picks its output: Main or one of the eight. A host that only offers the stereo layout, or that doesn't enable the aux outputs, gets every pad through Main: a pad routed to a missing output plays through Main rather than falling silent. The editor says "stereo only" when the host gave no aux outputs.

The layouts are listed multi-out first so hosts that pick the first one get it. The Audio Unit is the CLAP wrapped by clap-wrapper (ADR 0013), whose bus handling follows the CLAP's audio ports.

## Considered Options

- **Stereo only:** the simplest. Multi-out is what lets a drummer put the kick and snare on their own mixer channels, so it's worth the few lines.
- **Mono aux outputs:** fewer channels, but a stereo sample would have to be folded.

## Consequences

- The volume parameter scales every output.
- A host that opens the multi-out layout shows nine ports, whether or not any pad uses them. Most hosts leave the aux ones disabled until asked.
- `auval` checks the layout on macOS in CI. If a host rejects the multi-out layout, fall back to the stereo one by listing it first.

# Studio authoring QA repairs

Retested on 27 November 2026 with the Linux Tauri release, WebKitGTK and libdvdnav. The 13 saved projects from the [original authoring run](README.md) were opened in Studio and mastered to new output paths. The original projects and images served as playback baselines.

## Authoring findings

| Original finding | Fix and regression evidence |
| --- | --- |
| Failed encoder retry destroyed existing output | Studio stages the MPEG-2 encode and optional Line-21 injection before publishing. A failed cadence check over a 105,854-byte encode preserved its SHA-256. The failed job showed its error and cleared the preceding job’s report and library action. |
| Button graphics appeared in preview and disappeared on disc | Design identifies draft artwork. Prepare still menu composites the chosen background and button graphics, encodes a DVD frame and assigns it. The remote and overlay proof use the encoded background. For the Bonus Features button, 1,869 opaque artwork pixels were sampled in the **mastered menu VOB**. Mean absolute RGB error against the resized PNG dropped from 117.82 to 10.85 on the 0–255 scale. Browsing to a graphic also selects it in the inspector. |
| Still-only menus needed another conversion tool | Starting with a PNG background and clearing the menu video produced a blocking preflight item with a direct route to preparation. Preparing there and building produced a 2,975,744-byte ISO. The project records the source used for a prepared still so it can be edited and rendered again after reopening. |
| Removing a title or scene page redirected surviving links | Deletion reviews first play, entry and end commands, and buttons. References to the deleted object require a compatible replacement. Surviving destinations follow their original objects as the numbers shift. The episode and two-page scene reproductions passed. Deletion and link edits share one undo operation. Imported sidecar cell commands and alternate button banks are listed for manual review before applying. |
| Editable subtitles could be lost and prepared tracks could not be revised | Switching sources with dirty cues offers Save, Discard and Cancel. Cancel kept the draft and Save wrote the editable JSON before switching. Updating an assigned SUP replaced its bytes at the same path. A failed update preserved the previous valid stream. |
| Preflight missed incompatible audio slots shared by multiple titles | Studio and the compiler use the same slot compatibility rules and imported logical-slot mapping. The desktop regression assigns audio through the library and the prepared-title dialog. Preflight identifies all affected titles, disables Build and offers per-track editing and a group language correction. Applying a common language enables Build. |
| Long or short audio tails were invisible before mastering | Preflight shows picture and audio durations for each assigned track. A difference above 100 ms produces a warning describing the endpoint. On the stress project, Studio measured 122.689 s of picture and 123.552 s of audio and reported the trim before mastering. |
| Verifier plotted the short menu under disc-wide captions | Each tested VOB set has its own selectable timeline, duration and pack count. On the stress ISO the default title graph ends at **122.9 s / 49,394 packs**. Selecting the menu gives **3.4 s / 232 packs**. The 49,626-pack scan total stays visible. [Title graph](repaired-title-timeline.png) |
| Reference button copy targeted the first project menu | Studio remembers the selected project page, offers a destination picker and shows the number of existing buttons there. Copying two buttons from Big Buck Bunny targeted the chosen second scene page of the PAL feature. |
| Creating a series required moving each title to its VTS and switching workspaces to set its ending | The title wizard offers existing title sets and a new-set option. A fourth episode defaulted to VTS 1. Title settings exposes the guided playback-end control alongside QVM. |
| Scene-page generation failed when the artwork directory did not exist | Studio created the requested nested directory and wrote both MPEG-2 pages for the six-chapter PAL feature. |
| DVD-9 layer-break advice was ambiguous | The Big Buck Bunny reference reported 4,050,192 sectors, DVD-9 required and no suitable cell boundary. Single-layer projects receive the single-layer outcome. |
| Empty subtitle rows, overlapping new buttons, caption output, small build sizes and compact layout | The track placeholder is disabled and empty selection is ignored. A new button takes a free rectangle when one fits. Existing authored overlaps are retained. Injecting an SCC exposed a working Add to Asset Library action. Build results show smaller units, including 2.70 MiB for the series. At 1100 px both Canvas and Inspector were directly reachable. |

## Rebuilt discs and playback

| Projects rebuilt through Studio | Images | Chapter entries compared |
| --- | ---: | ---: |
| Short, PAL feature, episode collection, caption and audio mastering, kiosk, long-form stress | 6 | 14 |
| Button artwork, painted overlay and imported PAL round trip | 3 | 13 |
| Bundled templates | 4 | 17 |
| **Total** | **13** | **44** |

All 13 images matched their corresponding baselines for boot state, chapter destinations and first-picture hashes, available streams and their selection, and the enumerated menu directions and activations. Studio’s full-disc scans covered **72,891 VOB packs**, with **zero errors, zero simulated underflows and zero simulated overflows**. The series retained its one previously reported button-overlap warning. The newly prepared PNG and Bonus Features discs were additional targeted builds.

## Repeat the regressions

- Run `cargo test --workspace --offline` from the repository root and `npm test` in `apps/quark-studio`. The [native authoring tests](../../crates/quark-studio-bridge/tests/authoring_regressions.rs) cover failed replacement, shared-slot conflicts, duration cache invalidation, creating artwork folders, reopening artwork metadata and decoded menu pixels from an ISO. [Overlay tests](../../crates/quark-studio-bridge/tests/overlay_proof.rs) cover successful and failed SUP replacement. [Studio tests](../../apps/quark-studio/tests/authoringRepairs.test.mjs) cover link repair and button placement.
- On Linux with the Tauri release built, run `xvfb-run -a python3 apps/quark-studio/tests/shared_audio_slot_ui.py` from the repository root. The [desktop test](../../apps/quark-studio/tests/shared_audio_slot_ui.py) uses the bundled series assets, WebKitWebDriver and xdotool with a disposable project.

The playback comparisons used software navigation. Physical players, optical burning, physical layer changes, and Windows and macOS dialogs were outside this retest.

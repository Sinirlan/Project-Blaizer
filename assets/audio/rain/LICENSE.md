# Rain loop and thunder (Remaster rain, #201)

Embedded in the binaries with `include_bytes!` (crates/motorview/src/race_audio.rs `RAIN_WAV`, `THUNDER_WAV`).

| File | Source | Licence |
|---|---|---|
| rain_loop.wav | "Heavy raining, rain on tree, natural clear sound" by Abbas Ali (Pixabay user `adsabbhelp`, Pixabay sound 11938; 14:22, stereo, 44.1 kHz MP3, the file `adsabbhelp-heavy-raining-rain-on-tree-natural-clear-sound-abbas-ali-quiet-life-relaxing-music-11938.mp3`): 21.0 s to 51.5 s, mixed to mono, resampled to 32 kHz, the last 0.5 s crossfaded (equal power) over the first 0.5 s into a seamless 30.0 s loop, raised 16.1 dB to the RMS of the previous loop (peak 0.69); 16-bit PCM WAV | Pixabay Content License (**not CC0**) |
| thunder1.wav | `sfx100v2_thunder_01.ogg` of "100 CC0 SFX #2" by rubberduck (5.3 s, Vorbis): 0.35 s to 4.8 s, mixed to mono, resampled to 24 kHz, 0.03 s fade in and 0.6 s fade out, peak at 0.7; 16-bit PCM WAV (a near crack) | CC0 1.0 |
| thunder2.wav | "Rain, Long Thunder" by WuxiaScrub, `rain-thunder.ogg` (44 s): 20.9 s to 30.5 s (the rolling part, a little rain under it), mono, 24 kHz, 0.05 s fade in and 1.5 s fade out, peak at 0.7; 16-bit PCM WAV | CC0 1.0 |
| thunder3.wav | the same file, 32.0 s to 44.0 s (the distant rumble), mono, 24 kHz, 1 s fade in and 3.5 s fade out, peak at 0.7; 16-bit PCM WAV | CC0 1.0 |

Sources (fetched 2026-11-23, made with ffmpeg): https://opengameart.org/content/100-cc0-sfx-2, https://opengameart.org/content/rain-long-thunder

Licences: `rain_loop.wav` (2026-11-25, the previous loop, "Rain (loopable)" by Ylmir, CC0, was replaced) is under the Pixabay Content
License (https://pixabay.com/service/license-summary/): free to use, no attribution required, but not a CC0 / public-domain
dedication and not for standalone redistribution; it is shipped here at the project owner's decision. The three thunder files are CC0:
CC0 1.0 Universal (public domain dedication): https://creativecommons.org/publicdomain/zero/1.0/
No attribution is required; it is given here as a courtesy.

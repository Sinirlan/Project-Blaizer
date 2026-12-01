# Skyway train rumble (Remaster, Atlantika trains #756 phase 4)

Embedded in the binaries with `include_bytes!` (crates/motorview/src/race_audio.rs `TRAIN_WAV`).

| File | Source | Licence |
|---|---|---|
| train_loop.wav | "Train passing" by `freesound_community` (Pixabay sound 65882, 20.8 s, stereo, 24 kHz MP3, the file `freesound_community-train-passing-65882.mp3`; the account re-hosts Freesound uploads, the original upload was not traced): 5.5 s to 12.0 s (the loud, steady middle of the pass, within 1.5 dB), mixed to mono, kept at 24 kHz, the last 0.5 s crossfaded (equal power) over the first 0.5 s into a seamless 6.0 s loop, raised 5.6 dB to the RMS of NeoCity's `TRAIN2.WAV` less 2.2 dB (the peak is held at 0.98, so the `.esd` volume 3.5 in `assets/scenes/track04.esd` makes up the difference); 16-bit PCM WAV | Pixabay Content License (**not CC0**) |

Licence: the Pixabay Content License (https://pixabay.com/service/license-summary/): free to use, no attribution required, but not a
CC0 / public-domain dedication and not for standalone redistribution. It is shipped here at the project owner's decision (2026-11-30,
#756 phase 4), as the rain loop is (`assets/audio/rain/LICENSE.md`). Raise it before any `scripts/publish.sh --push`.

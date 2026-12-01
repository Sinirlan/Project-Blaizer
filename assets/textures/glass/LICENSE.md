# Glass pane atlas (Remaster glass curtain walls, #626, re-notes/09-remaster.md)

Embedded in the binaries with `include_bytes!` (crates/motorview/src/scene.rs `glass_atlas`).

| File | Source | Author | Licence |
|---|---|---|---|
| colour.png | Facade005_4K-PNG_Color.png, a 4 x 3-pane crop (512², x 1408 y 3584) box-downscaled to 256², A = 255 | ambientCG (Facade005) | CC0 1.0 |
| normal_rough.png | Facade005_4K-PNG_NormalGL.png (RGB, renormalised) + _Roughness.png (A), same crop and downscale | ambientCG (Facade005) | CC0 1.0 |

Made from the 4K PNG set in reference_materials/textures/facade/Facade005_4K-PNG with
`python3 -I tools/glass-bake/bake.py` (PIL + numpy; the crop is the one with the largest pane-to-pane brightness spread).

Facade005 by ambientCG (https://ambientcg.com/view?id=Facade005), released under the Creative Commons CC0 1.0
Universal Public Domain Dedication (https://creativecommons.org/publicdomain/zero/1.0/). No attribution is required;
it is given as a courtesy.

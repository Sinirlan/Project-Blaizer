# Scree gravel (Remaster world fill cliffs, #725, re-notes/09-remaster.md "Cliff material")

Embedded in the binaries with `include_bytes!` (crates/motorview/src/scene.rs `fill_material`, `fill_base`).

| File | Source | Author | Licence |
|---|---|---|---|
| colour.png | rocky_trail_02_diff_2k.jpg (rgb, × crevice darkening from rocky_trail_02_disp_2k.png, its mean colour pulled towards the cliff rock's) + the height (a), box-downscaled to 1024² | Poly Haven "Rocky Trail 02": Amal Kumar | CC0 1.0 |
| normal_rough.png | rocky_trail_02_nor_gl_2k.exr (rgb, OpenGL) + rocky_trail_02_rough_2k.exr (a), box-downscaled to 1024² | as above | CC0 1.0 |
| base.png | colour.png's rgb, box-downscaled to 256², a = 255 | as above | CC0 1.0 |

Source: https://polyhaven.com/a/rocky_trail_02 (the 2K set, in reference_materials/textures/ground/rocky_trail_02).
Made by `python3 -I re-notes/tools/cliff_tex.py`.

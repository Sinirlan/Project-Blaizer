# Cloud noise (REMASTER Dynamic sky, #629)

Precomputed textures of [@takram/three-clouds](https://github.com/takram-design-engineering/three-geospatial) 0.7.6,
as shipped by the WGSL port [webgpu-skyscape](https://github.com/nagoya0/webgpu-skyscape) (`public/clouds/`):

- `shape.bin`: cloud shape noise, 128 x 128 x 128, one byte a voxel (x fastest, then y, then z)
- `shape_detail.bin`: shape detail noise, 32 x 32 x 32, same layout
- `local_weather.png`: local weather, 512 x 512 RGBA, one channel per cloud layer (linear data)

The cloud model in `crates/motorview/src/cumulus.wgsl` is ported from takram's shaders by way of webgpu-skyscape's WGSL.
Both are MIT-licensed: `LICENSE-takram.txt` (Copyright (c) 2024 Shota Matsuda) and `LICENSE-webgpu-skyscape.txt`
(Copyright (c) 2026 nagoya0).

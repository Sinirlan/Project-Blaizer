# Moon disc (REMASTER Dynamic sky, #630)

`moon_albedo.png`: the Moon's near side as an orthographic disc, 1024 x 1024 RGBA8, north up, baked by
`re-notes/tools/moon_disc.py` from NASA's colour map of the Moon (`lroc_color_poles_4k.tif`, 4096 x 2048, equirectangular,
centred on 0 degrees longitude):

    python3 -I re-notes/tools/moon_disc.py lroc_color_poles_4k.tif assets/sky/moon/moon_albedo.png

Source: NASA Scientific Visualization Studio, CGI Moon Kit (https://svs.gsfc.nasa.gov/4720/), imagery from the Lunar
Reconnaissance Orbiter Camera (LROC), NASA/GSFC/Arizona State University. NASA media are generally not copyrighted
(https://www.nasa.gov/nasa-brand-center/images-and-media/); credit: "NASA's Scientific Visualization Studio / LRO". Check the
SVS page's own usage note again before publishing.

The map is albedo (a full moon is nearly flat-lit), so the shader lights the sphere from the recipe's phase.

`moon_relief.png` (#630 phase 2): the same disc from NASA's Moon height map (`ldem_16.tif`, LOLA, float32 km above the
1737.4 km sphere, 5760 x 2880, 16 px per degree), baked by the same script:

    python3 -I re-notes/tools/moon_disc.py --relief ldem_16.tif assets/sky/moon/moon_relief.png

RGB = the surface's tangent-space normal (east, north, up) with the slopes times 4 (for 8-bit precision; shader
`MOON_RELIEF_BAKE` divides it out), stored as n * 0.5 + 0.5, the slopes faded to the smooth sphere near the limb; A = the
height, (km + 10) / 21. Height data: Lunar Orbiter Laser Altimeter (LOLA), NASA/GSFC, via the same SVS CGI Moon Kit;
credit "NASA's Scientific Visualization Studio / LRO / LOLA".
The source `.tif` files are never committed (`.gitignore`).

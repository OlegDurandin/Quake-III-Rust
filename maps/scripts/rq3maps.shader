// Shaders of the project's own maps: tinted versions of retail images
// (referenced by name; no image data here).

textures/rq3/grass
{
	surfaceparm trans	// flat: no shadow worth a trace (see rq3f/)
	qer_editorimage textures/organics/grass3.tga
	{
		map textures/organics/grass3.tga
		rgbGen const ( 0.42 0.72 0.30 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/foliage
{
	qer_editorimage textures/organics/grass3.tga
	{
		map textures/organics/grass3.tga
		rgbGen const ( 0.28 0.55 0.20 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/asphalt
{
	surfaceparm trans	// flat: no shadow worth a trace (see rq3f/)
	qer_editorimage textures/base_wall/concrete_dark.tga
	{
		map textures/base_wall/concrete_dark.tga
		rgbGen const ( 0.50 0.50 0.55 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

// rq3dm3 surfaces: one stage tinted by a constant colour, then the lightmap

textures/rq3/pavement
{
	surfaceparm trans	// flat: no shadow worth a trace (see rq3f/)
	qer_editorimage textures/base_wall/concrete.tga
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.56 0.55 0.53 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/marking
{
	surfaceparm trans	// flat: no shadow worth a trace (see rq3f/)
	qer_editorimage textures/base_wall/concrete.tga
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 1.25 1.25 1.2 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/panel
{
	qer_editorimage textures/base_wall/concrete.tga
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.92 0.88 0.80 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/panel_dark
{
	qer_editorimage textures/base_wall/concrete.tga
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.62 0.62 0.64 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/glass
{
	qer_editorimage textures/base_wall/chrome_env.tga
	{
		map textures/base_wall/chrome_env.tga
		rgbGen const ( 0.16 0.22 0.30 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/bark
{
	qer_editorimage textures/organics/dirt.tga
	{
		map textures/organics/dirt.tga
		rgbGen const ( 0.50 0.38 0.28 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/car_red
{
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.75 0.12 0.10 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/car_blue
{
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.15 0.25 0.60 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/car_white
{
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 1.10 1.10 1.10 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/car_black
{
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.18 0.18 0.20 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/car_silver
{
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.80 0.82 0.85 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/rail
{
	surfaceparm trans	// flat: no shadow worth a trace (see rq3f/)
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.85 0.85 0.85 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/signal
{
	qer_editorimage textures/base_trim/pewter.tga
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.20 0.22 0.20 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

textures/rq3/paving
{
	surfaceparm trans	// flat: no shadow worth a trace (see rq3f/)
	qer_editorimage textures/gothic_floor/blocks17floor.tga
	{
		map textures/gothic_floor/blocks17floor.tga
		rgbGen const ( 0.72 0.70 0.66 )
	}
	{
		map $lightmap
		blendFunc GL_DST_COLOR GL_ZERO
	}
}

// Far shaders: the city outside the fence. No lightmap (it would cost
// most of the light time for surfaces nobody reaches); a fixed colour
// about as bright as the lit versions under the sky. trans keeps them
// out of the light tracer (it tests every surface in the big open leaf),
// nonsolid out of collision and bot navigation: the fence clip keeps
// players in. The ground is the sky box floor and stays solid.

textures/rq3f/ground
{
	qer_editorimage textures/base_wall/concrete.tga
	surfaceparm nolightmap
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.35 0.34 0.33 )
	}
}

textures/rq3f/asphalt
{
	qer_editorimage textures/base_wall/concrete_dark.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/concrete_dark.tga
		rgbGen const ( 0.31 0.31 0.34 )
	}
}

textures/rq3f/marking
{
	qer_editorimage textures/base_wall/concrete.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.78 0.78 0.74 )
	}
}

textures/rq3f/grass
{
	qer_editorimage textures/organics/grass3.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/organics/grass3.tga
		rgbGen const ( 0.26 0.45 0.19 )
	}
}

textures/rq3f/foliage
{
	qer_editorimage textures/organics/grass3.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/organics/grass3.tga
		rgbGen const ( 0.17 0.34 0.12 )
	}
}

textures/rq3f/bark
{
	qer_editorimage textures/organics/dirt.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/organics/dirt.tga
		rgbGen const ( 0.31 0.24 0.17 )
	}
}

textures/rq3f/panel
{
	qer_editorimage textures/base_wall/concrete.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.34 0.33 0.30 )
	}
}

textures/rq3f/panel_dark
{
	qer_editorimage textures/base_wall/concrete.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.23 0.23 0.24 )
	}
}

textures/rq3f/glass
{
	qer_editorimage textures/base_wall/chrome_env.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/chrome_env.tga
		rgbGen const ( 0.10 0.14 0.19 )
	}
}

textures/rq3f/brick
{
	qer_editorimage textures/gothic_wall/church_brick3.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/gothic_wall/church_brick3.tga
		rgbGen const ( 0.37 0.37 0.37 )
	}
}

textures/rq3f/roof
{
	qer_editorimage textures/gothic_wall/slateroofc.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/gothic_wall/slateroofc.tga
		rgbGen const ( 0.37 0.37 0.37 )
	}
}

textures/rq3f/concrete
{
	qer_editorimage textures/base_wall/concrete.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/concrete.tga
		rgbGen const ( 0.37 0.37 0.37 )
	}
}

textures/rq3f/metal
{
	qer_editorimage textures/base_wall/metaltech12final.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_wall/metaltech12final.tga
		rgbGen const ( 0.37 0.37 0.37 )
	}
}

textures/rq3f/rail
{
	qer_editorimage textures/base_trim/pewter.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/base_trim/pewter.tga
		rgbGen const ( 0.53 0.53 0.53 )
	}
}

textures/rq3f/facade
{
	qer_editorimage textures/rq3/facade.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/rq3/facade.tga
		tcMod scale 0.53 0.3333
		rgbGen const ( 0.35 0.34 0.32 )
	}
}

textures/rq3f/facade_dark
{
	qer_editorimage textures/rq3/facade.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/rq3/facade.tga
		tcMod scale 0.53 0.3333
		rgbGen const ( 0.25 0.25 0.27 )
	}
}

textures/rq3f/facade_brick
{
	qer_editorimage textures/rq3/facade.tga
	surfaceparm nolightmap
	surfaceparm trans
	surfaceparm nonsolid
	{
		map textures/rq3/facade.tga
		tcMod scale 0.53 0.3333
		rgbGen const ( 0.30 0.19 0.15 )
	}
}

// pj_dm9sky lit by its sun only. The sky box of rq3dm3 spans the whole
// city, and q3map_surfacelight would make thousands of area lights of it
// (hours of -light); worldspawn's ambient stands in for the sky fill.
textures/rq3/sky
{
	qer_editorimage textures/skies/toxicbluesky.tga
	surfaceparm sky
	surfaceparm noimpact
	surfaceparm nomarks
	surfaceparm nolightmap
	q3map_globaltexture
	q3map_sun	1 .95 .85 220 135 55

	skyparms - 512 -
	{
		map textures/skies/bluedimclouds.tga
		tcMod scale 3 2
		tcMod scroll 0.15 0.15
		depthWrite
	}
	{
		map textures/skies/topclouds.tga
		blendFunc GL_ONE GL_ONE
		tcMod scale 3 3
		tcMod scroll 0.05 0.05
	}
}

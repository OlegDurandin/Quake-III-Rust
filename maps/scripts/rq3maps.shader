// Shaders of the project's own maps: tinted versions of retail images
// (referenced by name; no image data here).

textures/rq3/grass
{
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

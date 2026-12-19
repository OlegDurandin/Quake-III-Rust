enable wgpu_ray_query;

// gi_common.wgsl's tracing with ray queries against the world's
// triangles (gi.rs builds them into an acceleration structure).

@group(0) @binding(2) var world: acceleration_structure;
// xyz of each vertex
@group(0) @binding(3) var<storage, read> positions: array<f32>;
@group(0) @binding(4) var<storage, read> indices: array<u32>;

fn vertex(i: u32) -> vec3<f32> {
	return vec3<f32>(positions[3u * i], positions[3u * i + 1u], positions[3u * i + 2u]);
}

fn trace(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> Hit {
	var rq: ray_query;
	rayQueryInitialize(&rq, world, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xffu, 0.0, tmax, o, d));
	rayQueryProceed(&rq);
	let i = rayQueryGetCommittedIntersection(&rq);
	if (i.kind == RAY_QUERY_INTERSECTION_NONE) {
		return Hit(false, vec3<f32>(0.0), vec3<f32>(0.0));
	}
	let k = 3u * i.primitive_index;
	let a = vertex(indices[k]);
	var n = normalize(cross(vertex(indices[k + 1u]) - a, vertex(indices[k + 2u]) - a));
	if (dot(n, d) > 0.0) {
		n = -n;
	}
	return Hit(true, o + d * i.t, n);
}

fn visible(a: vec3<f32>, b: vec3<f32>) -> f32 {
	let to = b - a;
	let dist = length(to);
	var rq: ray_query;
	rayQueryInitialize(&rq, world, RayDesc(RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT, 0xffu, 0.0, max(dist - 1.0, 0.0), a, to / dist));
	rayQueryProceed(&rq);
	return select(0.0, 1.0, rayQueryGetCommittedIntersection(&rq).kind == RAY_QUERY_INTERSECTION_NONE);
}

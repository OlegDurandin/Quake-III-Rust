//! The AAS file format: constants and the records stored in the lumps.
//!
//! Port of `code/botlib/aasfile.h`. AAS (Area Awareness System) files
//! describe the walkable space of a map as convex areas, with
//! precomputed reachabilities between them and a cluster/portal split
//! for routing.
//!
//! Index zero of edges, faces, areas and nodes is a dummy. A node child of
//! zero is a solid leaf; a negative child is `-areanum`. A positive face
//! index in an area's face list means the face plane normal points into the
//! area. Cluster portal areas store the negative portal number as cluster.

use q3_shared::math::Vec3;

/// "EAAS" little-endian.
pub const AASID: i32 = i32::from_le_bytes(*b"EAAS");
pub const AASVERSION_OLD: i32 = 4;
pub const AASVERSION: i32 = 5;

// presence types
pub const PRESENCE_NONE: i32 = 1;
pub const PRESENCE_NORMAL: i32 = 2;
pub const PRESENCE_CROUCH: i32 = 4;

// travel types
pub const MAX_TRAVELTYPES: usize = 32;
pub const TRAVEL_INVALID: i32 = 1;
pub const TRAVEL_WALK: i32 = 2;
pub const TRAVEL_CROUCH: i32 = 3;
pub const TRAVEL_BARRIERJUMP: i32 = 4;
pub const TRAVEL_JUMP: i32 = 5;
pub const TRAVEL_LADDER: i32 = 6;
pub const TRAVEL_WALKOFFLEDGE: i32 = 7;
pub const TRAVEL_SWIM: i32 = 8;
pub const TRAVEL_WATERJUMP: i32 = 9;
pub const TRAVEL_TELEPORT: i32 = 10;
pub const TRAVEL_ELEVATOR: i32 = 11;
pub const TRAVEL_ROCKETJUMP: i32 = 12;
pub const TRAVEL_BFGJUMP: i32 = 13;
pub const TRAVEL_GRAPPLEHOOK: i32 = 14;
pub const TRAVEL_DOUBLEJUMP: i32 = 15;
pub const TRAVEL_RAMPJUMP: i32 = 16;
pub const TRAVEL_STRAFEJUMP: i32 = 17;
pub const TRAVEL_JUMPPAD: i32 = 18;
pub const TRAVEL_FUNCBOB: i32 = 19;

/// Mask for the travel type; the upper bits hold travel flags.
pub const TRAVELTYPE_MASK: i32 = 0xFF_FFFF;
pub const TRAVELFLAG_NOTTEAM1: i32 = 1 << 24;
pub const TRAVELFLAG_NOTTEAM2: i32 = 2 << 24;

// face flags
pub const FACE_SOLID: i32 = 1;
pub const FACE_LADDER: i32 = 2;
pub const FACE_GROUND: i32 = 4;
pub const FACE_GAP: i32 = 8;
pub const FACE_LIQUID: i32 = 16;
pub const FACE_LIQUIDSURFACE: i32 = 32;
pub const FACE_BRIDGE: i32 = 64;

// area contents
pub const AREACONTENTS_WATER: i32 = 1;
pub const AREACONTENTS_LAVA: i32 = 2;
pub const AREACONTENTS_SLIME: i32 = 4;
pub const AREACONTENTS_CLUSTERPORTAL: i32 = 8;
pub const AREACONTENTS_TELEPORTAL: i32 = 16;
pub const AREACONTENTS_ROUTEPORTAL: i32 = 32;
pub const AREACONTENTS_TELEPORTER: i32 = 64;
pub const AREACONTENTS_JUMPPAD: i32 = 128;
pub const AREACONTENTS_DONOTENTER: i32 = 256;
pub const AREACONTENTS_VIEWPORTAL: i32 = 512;
pub const AREACONTENTS_MOVER: i32 = 1024;
pub const AREACONTENTS_NOTTEAM1: i32 = 2048;
pub const AREACONTENTS_NOTTEAM2: i32 = 4096;
pub const AREACONTENTS_MODELNUMSHIFT: i32 = 24;
pub const AREACONTENTS_MAXMODELNUM: i32 = 0xFF;
pub const AREACONTENTS_MODELNUM: i32 = AREACONTENTS_MAXMODELNUM << AREACONTENTS_MODELNUMSHIFT;

// area flags
pub const AREA_GROUNDED: i32 = 1;
pub const AREA_LADDER: i32 = 2;
pub const AREA_LIQUID: i32 = 4;
pub const AREA_DISABLED: i32 = 8;
pub const AREA_BRIDGE: i32 = 16;

// lumps
pub const AAS_LUMPS: usize = 14;
pub const AASLUMP_BBOXES: usize = 0;
pub const AASLUMP_VERTEXES: usize = 1;
pub const AASLUMP_PLANES: usize = 2;
pub const AASLUMP_EDGES: usize = 3;
pub const AASLUMP_EDGEINDEX: usize = 4;
pub const AASLUMP_FACES: usize = 5;
pub const AASLUMP_FACEINDEX: usize = 6;
pub const AASLUMP_AREAS: usize = 7;
pub const AASLUMP_AREASETTINGS: usize = 8;
pub const AASLUMP_REACHABILITY: usize = 9;
pub const AASLUMP_NODES: usize = 10;
pub const AASLUMP_PORTALS: usize = 11;
pub const AASLUMP_PORTALINDEX: usize = 12;
pub const AASLUMP_CLUSTERS: usize = 13;

/// `aas_bbox_t`: a bounding box for a presence type.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasBBox {
    pub presencetype: i32,
    pub flags: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
}

/// `aas_reachability_t`: a way to get from one area to another.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasReachability {
    /// Number of the reachable area.
    pub areanum: i32,
    /// Face towards the other area.
    pub facenum: i32,
    /// Edge towards the other area.
    pub edgenum: i32,
    /// Start point of the inter-area movement.
    pub start: Vec3,
    /// End point of the inter-area movement.
    pub end: Vec3,
    /// Travel type plus travel flags.
    pub traveltype: i32,
    /// Travel time in hundredths of a second.
    pub traveltime: u16,
}

/// `aas_areasettings_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasAreaSettings {
    pub contents: i32,
    pub areaflags: i32,
    pub presencetype: i32,
    /// Cluster the area belongs to; negative for a portal area.
    pub cluster: i32,
    /// Number of the area within its cluster.
    pub clusterareanum: i32,
    pub numreachableareas: i32,
    pub firstreachablearea: i32,
}

/// `aas_portal_t`: a cluster portal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasPortal {
    pub areanum: i32,
    pub frontcluster: i32,
    pub backcluster: i32,
    /// Number of the portal area in the front and back cluster.
    pub clusterareanum: [i32; 2],
}

/// `aas_cluster_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasCluster {
    pub numareas: i32,
    /// Number of areas with reachabilities.
    pub numreachabilityareas: i32,
    pub numportals: i32,
    pub firstportal: i32,
}

/// `aas_plane_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasPlane {
    pub normal: Vec3,
    pub dist: f32,
    pub kind: i32,
}

/// `aas_edge_t`: two vertex indexes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasEdge {
    pub v: [i32; 2],
}

/// `aas_face_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasFace {
    pub planenum: i32,
    pub faceflags: i32,
    pub numedges: i32,
    /// Into the edge index.
    pub firstedge: i32,
    /// Area at the front of the plane.
    pub frontarea: i32,
    /// Area at the back of the plane.
    pub backarea: i32,
}

/// `aas_area_t`: a convex area.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasArea {
    pub areanum: i32,
    pub numfaces: i32,
    /// Into the face index.
    pub firstface: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub center: Vec3,
}

/// `aas_node_t`: a node of the area BSP tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasNode {
    pub planenum: i32,
    /// Positive: node; negative: `-areanum`; zero: solid.
    pub children: [i32; 2],
}

/// `aas_lump_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasLump {
    pub fileofs: i32,
    pub filelen: i32,
}

/// `aas_header_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasHeader {
    pub ident: i32,
    pub version: i32,
    pub bspchecksum: i32,
    pub lumps: [AasLump; AAS_LUMPS],
}

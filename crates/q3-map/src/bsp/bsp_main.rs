//! Port of q3map/bsp.c: the BSP stage driver (`q3map [options] mapfile`).

use super::{Bsp, CList, Options, PLANENUM_LEAF, Tree};
use crate::bspfile::BspFile;
use crate::cmdlib::{
    GameDirs, Result, atof, atoi, default_extension, expand_arg, float_time, set_verbose, strip_extension, verbose,
};
use crate::threads::Threads;
use crate::{bail, printf, qprintf};

/// Stack size of the thread the BSP stage runs on: `FloodPortals_r`,
/// `FilterBrushIntoTree_r` and friends recurse as deep as the tree (C
/// relies on a large main-thread stack).
const BSP_STACK_SIZE: usize = 512 << 20;

impl Bsp {
    /// `ProcessWorldModel`.
    fn process_world_model(&mut self) -> Result<()> {
        self.begin_model()?;
        let e = 0;
        self.entities[e].first_draw_surf = 0; //numMapDrawSurfs;

        // check for patches with adjacent edges that need to LOD together
        self.patch_map_draw_surfs(e)?;

        // build an initial bsp tree using all of the sides
        // of all of the structural brushes
        let list: Vec<usize> = self.entities[0].brushes.iter().copied().collect();
        let faces = self.make_bsp_face_list(&list, false);
        let mut tree = self.face_bsp(faces)?;
        self.make_tree_portals(&mut tree)?;
        self.filter_brushes_into_tree(e, &mut tree, false)?;

        // see if the bsp is completely enclosed
        let leaked;
        if self.flood_entities(&mut tree) {
            // rebuild a better bsp tree using only the
            // sides that are visible from the inside
            self.fill_outside(&mut tree);

            // chop the sides to the convex hull of
            // their visible fragments, giving us the smallest
            // polygons
            self.clip_sides_into_tree(e, &tree)?;

            let faces = self.make_bsp_face_list(&list, true);
            tree = self.face_bsp(faces)?;
            self.make_tree_portals(&mut tree)?;
            self.filter_brushes_into_tree(e, &mut tree, false)?;
            leaked = false;
        } else {
            printf!("**********************\n");
            printf!("******* leaked *******\n");
            printf!("**********************\n");
            self.leak_file(&tree)?;
            if self.opt.leaktest {
                printf!("--- MAP LEAKED, ABORTING LEAKTEST ---\n");
                std::process::exit(0);
            }
            leaked = true;

            // chop the sides to the convex hull of
            // their visible fragments, giving us the smallest
            // polygons
            self.clip_sides_into_tree(e, &tree)?;
        }

        // save out information for visibility processing
        self.number_clusters(&mut tree)?;
        if !leaked {
            self.write_portal_file(&tree)?;
        }
        if self.opt.glview {
            // WriteGLView (gldraw/glfile.c) is not ported
            printf!("WARNING: -glview is not supported\n");
        }
        self.flood_areas(&mut tree)?;

        // add references to the detail brushes
        self.filter_brushes_into_tree(e, &mut tree, true)?;

        // create drawsurfs for triangle models
        self.add_triangle_models()?;

        // drawsurfs that cross fog boundaries will need to
        // be split along the bound
        if !self.opt.nofog {
            self.fog_draw_surfs()?; // may fragment drawsurfs
        }

        // subdivide each drawsurf as required by shader tesselation
        if !self.opt.nosubdivide {
            self.subdivide_draw_surfs(e)?;
        }

        // merge together all common shaders on the same plane and remove
        // all colinear points, so extra tjunctions won't be generated
        if !self.opt.nomerge {
            self.merge_sides(e); // !@# testing
        }

        // add in any vertexes required to fix tjunctions
        if !self.opt.notjunc {
            self.fix_t_junctions(e)?;
        }

        // allocate lightmaps for faces and patches
        self.allocate_lightmaps(e)?;

        // add references to the final drawsurfs in the apropriate clusters
        self.filter_drawsurfs_into_tree(e, &mut tree)?;

        let head = tree.headnode;
        self.end_model(&tree, head)
    }

    /// `ProcessSubModel`.
    fn process_sub_model(&mut self) -> Result<()> {
        self.begin_model()?;
        let e = self.entity_num;
        self.entities[e].first_draw_surf = self.draw_surfs.len();
        self.patch_map_draw_surfs(e)?;

        // just put all the brushes in an empty leaf
        // FIXME: patches?
        let mut tree = Tree::new();
        let node = tree.alloc_node();
        tree.nodes[node].planenum = PLANENUM_LEAF;
        let mut brushlist = CList::new();
        for &b in self.entities[e].brushes.iter() {
            brushlist.push_front(self.brushes[b].clone());
        }
        tree.nodes[node].brushlist = brushlist;
        tree.headnode = node;

        self.clip_sides_into_tree(e, &tree)?;

        // subdivide each drawsurf as required by shader tesselation or fog
        if !self.opt.nosubdivide {
            self.subdivide_draw_surfs(e)?;
        }

        // merge together all common shaders on the same plane and remove
        // all colinear points, so extra tjunctions won't be generated
        if !self.opt.nomerge {
            self.merge_sides(e); // !@# testing
        }

        // add in any vertexes required to fix tjunctions
        if !self.opt.notjunc {
            self.fix_t_junctions(e)?;
        }

        // allocate lightmaps for faces and patches
        self.allocate_lightmaps(e)?;

        // add references to the final drawsurfs in the apropriate clusters
        self.filter_drawsurfs_into_tree(e, &mut tree)?;

        self.end_model(&tree, node)
    }

    /// `ProcessModels`.
    fn process_models(&mut self) -> Result<()> {
        let old_verbose = verbose();
        self.begin_bsp_file();
        let result = (|| {
            for n in 0..self.entities.len() {
                self.entity_num = n;
                let ent = &self.entities[n];
                if ent.brushes.is_empty() && ent.patches.is_empty() {
                    continue;
                }
                qprintf!("############### model {} ###############\n", self.out.models.len());
                if n == 0 {
                    self.process_world_model()?;
                } else {
                    self.process_sub_model()?;
                }
                if !self.opt.verboseentities {
                    set_verbose(false); // don't bother printing submodels
                }
            }
            Ok(())
        })();
        set_verbose(old_verbose);
        result
    }

    /// `OnlyEnts`: replaces the entity lump of an existing BSP.
    fn only_ents(&mut self, name: &str) -> Result<()> {
        let out = format!("{}.bsp", self.source);
        self.out = BspFile::load_file(&out)?;
        self.entities.clear();
        self.load_map_file(name)?;
        self.set_model_numbers();
        self.set_light_styles()?;
        self.unparse_entities()?;
        self.out.write_file(&out)
    }
}

/// `Bspinfo`.
fn bspinfo(files: &[String]) -> Result<()> {
    if files.is_empty() {
        printf!("No files to dump info for.\n");
        return Ok(());
    }
    for f in files {
        printf!("---------------------\n");
        let source = default_extension(f, ".bsp");
        let size = std::fs::metadata(&source).map(|m| m.len()).unwrap_or(0);
        printf!("{}: {}\n", source, size);
        let bsp = BspFile::load_file(&source)?;
        let num_entities = bsp.parse_entities()?.len();
        bsp.print_sizes(num_entities);
        printf!("---------------------\n");
    }
    Ok(())
}

/// `main` of q3map/bsp.c for everything but `-vis`/`-light` (dispatched by
/// the binary): `q3map [options] mapfile`, or `q3map -info files...`.
/// `args` excludes the program name. The stage runs on a thread with a
/// large stack because the tree recursions are as deep as the BSP.
pub fn main(args: &[String]) -> Result<()> {
    let args = args.to_vec();
    std::thread::Builder::new()
        .name("q3map-bsp".into())
        .stack_size(BSP_STACK_SIZE)
        .spawn(move || bsp_main(&args))
        .map_err(|e| crate::cmdlib::Error(format!("can't start the BSP thread: {e}")))?
        .join()
        .unwrap_or_else(|_| Err(crate::cmdlib::Error("the BSP stage panicked".into())))
}

/// `main` (bsp.c), on the big-stack thread.
fn bsp_main(args: &[String]) -> Result<()> {
    printf!("Q3Map v1.0s (c) 1999 Id Software Inc.\n");

    if args.is_empty() {
        bail!("usage: q3map [options] mapfile");
    }

    // check for general program options
    match args[0].as_str() {
        "-info" => return bspinfo(&args[1..]),
        "-vlight" | "-vsound" => bail!("q3map {} is not supported", args[0]),
        _ => {}
    }

    // do a bsp if nothing else was specified
    printf!("---- q3map ----\n");

    let mut opt = Options::default();
    let mut i = 0;
    let arg = |i: usize| -> Result<&str> {
        match args.get(i) {
            Some(a) => Ok(a.as_str()),
            None => bail!("usage: q3map [options] mapfile"),
        }
    };
    while i < args.len() {
        match args[i].as_str() {
            "-tempname" => {
                i += 1;
                opt.tempsource = arg(i)?.to_owned();
            }
            "-threads" => {
                opt.threads = atoi(arg(i + 1)?);
                i += 1;
            }
            "-glview" => opt.glview = true,
            "-v" => {
                printf!("verbose = true\n");
                set_verbose(true);
            }
            "-draw" => printf!("drawflag = true\n"),
            "-nowater" => {
                printf!("nowater = true\n");
                opt.nowater = true;
            }
            "-noopt" => {
                printf!("noopt = true\n");
                opt.noopt = true;
            }
            "-nofill" => {
                printf!("nofill = true\n");
                opt.nofill = true;
            }
            "-nodetail" => {
                printf!("nodetail = true\n");
                opt.nodetail = true;
            }
            "-fulldetail" => {
                printf!("fulldetail = true\n");
                opt.fulldetail = true;
            }
            "-onlyents" => {
                printf!("onlyents = true\n");
                opt.onlyents = true;
            }
            "-onlytextures" => {
                printf!("onlytextures = true\n"); // FIXME: make work again!
                opt.onlytextures = true;
            }
            "-micro" => {
                opt.microvolume = atof(arg(i + 1)?) as f32;
                printf!("microvolume = {:.6}\n", opt.microvolume);
                i += 1;
            }
            "-nofog" => {
                printf!("nofog = true\n");
                opt.nofog = true;
            }
            "-nosubdivide" => {
                printf!("nosubdivide = true\n");
                opt.nosubdivide = true;
            }
            "-leaktest" => {
                printf!("leaktest = true\n");
                opt.leaktest = true;
            }
            "-verboseentities" => {
                printf!("verboseentities = true\n");
                opt.verboseentities = true;
            }
            "-nocurves" => {
                opt.no_curve_brushes = true;
                printf!("no curve brushes\n");
            }
            "-notjunc" => {
                opt.notjunc = true;
                printf!("no tjunction fixing\n");
            }
            "-expand" => {
                opt.test_expand = true;
                printf!("Writing expanded.map.\n");
            }
            "-showseams" => {
                opt.showseams = true;
                printf!("Showing seams on terrain.\n");
            }
            "-tmpout" => {} // outbase is never used
            "-fakemap" => {
                opt.fakemap = true;
                printf!("will generate fakemap.map\n");
            }
            "-samplesize" => {
                opt.samplesize = atoi(arg(i + 1)?).max(1);
                i += 1;
                printf!("lightmap sample size is {0}x{0} units\n", opt.samplesize);
            }
            a if a.starts_with('-') => bail!("Unknown option \"{}\"", a),
            _ => break,
        }
        i += 1;
    }

    if i + 1 != args.len() {
        bail!("usage: q3map [options] mapfile");
    }
    let mapfile = args[i].as_str();

    let start = float_time();

    Threads::from_arg(opt.threads).announce();
    let dirs = GameDirs::set_qdir_from_path(mapfile, None)?;

    let source = strip_extension(&expand_arg(mapfile)).to_owned();

    // delete portal and line files
    let _ = std::fs::remove_file(format!("{source}.prt"));
    let _ = std::fs::remove_file(format!("{source}.lin"));

    let mut name = expand_arg(mapfile);
    if !name.ends_with(".reg") {
        // if we are doing a full map, delete the last saved region map
        let _ = std::fs::remove_file(format!("{source}.reg"));
        name = default_extension(&name, ".map"); // might be .reg
    }

    let mut bsp = Bsp::new(opt, dirs);
    bsp.source = source;

    // if onlyents, just grab the entites and resave
    if bsp.opt.onlyents {
        return bsp.only_ents(&name);
    }

    // if onlytextures, just grab the textures and resave
    if bsp.opt.onlytextures {
        bail!("-onlytextures isn't working now...");
    }

    // start from scratch
    bsp.load_shader_info()?;

    // load original file from temp spot in case it was renamed by the editor on the way in
    let tempsource = bsp.opt.tempsource.clone();
    if !tempsource.is_empty() {
        bsp.load_map_file(&tempsource)?;
    } else {
        bsp.load_map_file(&name)?;
    }

    bsp.set_model_numbers();
    bsp.set_light_styles()?;

    bsp.process_models()?;

    bsp.end_bsp_file()?;

    let end = float_time();
    printf!("{:5.0} seconds elapsed\n", end - start);

    // remove temp name if appropriate
    if !tempsource.is_empty() {
        let _ = std::fs::remove_file(&tempsource);
    }
    Ok(())
}

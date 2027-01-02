//! What primitives, cuts and coverings make of a source text.

mod measure;

use em_base::{v3, Aabb, V3};
use em_geo::Mesh;
use em_lang::{Cache, Film};
use measure::{closed, items, volume, whole};
use std::sync::Arc;

#[test]
fn a_cut_shows_the_inner_material() {
    let i = items("solid 4,4,4 len(p-(0,2,0))-2 cut p.y-2.31 matte color=red inner wax");
    let names: Vec<&str> = i[0].materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["matte", "wax"]);
    let m = &i[0].shape.mesh;
    for (t, tri) in m.tri.iter().enumerate() {
        let off = tri.iter().map(|&i| m.p[i as usize].y - 2.31).fold(-9.0, f32::max);
        assert!(if m.slot_of(t) == 1 { off.abs() < 1e-3 } else { off < 1e-3 }, "triangle {t}: {off}");
    }
}

/// It is pressed together first, and then set smaller.
#[test]
fn a_line_is_set_so_that_it_fits() {
    let size = |words: &str| items(&format!("text \"MARLOW\" 9 {words}"))[0].shape.mesh.bounds().size();
    let [free, wide, near, tight] = ["", "within 99", "within 40", "within 20"].map(size);
    assert!(free.x > 45.0 && wide == free);
    assert!((38.0..40.01).contains(&near.x) && near.y == free.y, "{near:?}");
    assert!((19.0..20.01).contains(&tight.x) && tight.y < 0.7 * free.y, "{tight:?}");
}

/// Water on the level is as round as its foot. On a slope it hangs downhill, and
/// where that is too steep for so much of it, it is told.
#[test]
fn water_lies_as_it_would() {
    let bead = |words: &str| items(&format!("bead .4,.4,.17 {words} water"))[0].shape.mesh.clone();
    let middle = |m: &Mesh| {
        let top = m.p.iter().copied().reduce(|a, b| if b.y > a.y { b } else { a }).unwrap();
        assert!(volume(m) > 0.0);
        top.x
    };
    let (level, slope) = (bead(""), bead("slope 60"));
    assert!(middle(&level).abs() < 0.02 && middle(&slope) > 0.02, "{} {}", middle(&level), middle(&slope));
    assert!((volume(&slope) / volume(&level) - 1.0).abs() < 0.12, "{} {}", volume(&slope), volume(&level));
    let film = Film::compile("bead 2,2,1.4 slope 90 water\nvoid").unwrap();
    let e = film.stage(0, Cache::default()).and_then(|mut s| s.scene(0)).err().expect("it runs down");
    assert!(e[0].msg.contains("does not hold"), "{e:?}");
}

/// No two windows are alike, but the same one stays as it is.
#[test]
fn every_pane_has_its_own_rain() {
    let drops = |src: &str| items(src).iter().map(|i| i.shape.mesh.p.clone()).filter(|p| p.len() > 1000).collect::<Vec<_>>();
    let two = drops("rainpane 20 20 at -15,0\nrainpane 20 20 at 15,0");
    assert!(two.len() == 2 && two[0] != two[1]);
    assert_eq!(two, drops("rainpane 20 20 at -15,0\nrainpane 20 20 at 15,0"));
    // A drizzle has left small ones only, and a camera close by gets finer ones.
    let count = |words: &str| drops(&format!("rainpane 20 20 seed 3 runs 0 {words}")).iter().map(Vec::len).sum::<usize>();
    assert!(count("detail 3") > count("") * 5 / 4, "{} {}", count("detail 3"), count(""));
    let deep = |words: &str| drops(&format!("rainpane 20 20 seed 3 runs 0 {words}"))[0].iter().map(|p| p.z.abs()).fold(0.0, f32::max);
    assert!(deep("big .1") < 0.6 * deep("") && deep("greasy 1") > 1.3 * deep(""), "{} {} {}", deep("big .1"), deep(""), deep("greasy 1"));
}

#[test]
fn turned_things_may_be_open_in_the_middle() {
    use std::f32::consts::PI;
    for (src, want) in [
        ("cyl 3 5 hole 1 round 0", PI * 8.0 * 5.0),
        // The section of a ring closes itself.
        ("lathe 3,0 4,0 4,2 3,2", PI * 7.0 * 2.0),
        // A tube: a wall without a floor.
        ("lathe 3,0 3,10 shell .2", 2.0 * PI * 2.9 * 0.2 * 10.0),
        ("lathe 0,0 3,0 3,10 shell .2", PI * 9.0 * 0.2 + 2.0 * PI * 2.9 * 0.2 * 9.8),
        // An outline may run the other way.
        ("lathe 3,2 4,2 4,0 3,0", PI * 7.0 * 2.0),
        ("lathe 3,0 3,4 6,4 6,0 3,0 glass", PI * 27.0 * 4.0),
        ("lathe 0,2 3,2 3,0 0,0 round .1", PI * 9.0 * 2.0),
    ] {
        let m = &items(src)[0].shape.mesh;
        assert!((volume(m) / want - 1.0).abs() < 0.03, "{src}: {} instead of {want}", volume(m));
        assert!(closed(m), "{src} has a gap");
    }
}

/// What is wrong with a source, in the program's words.
fn fault(src: &str) -> String {
    let film = match Film::compile(&format!("{src}\nvoid")) {
        Ok(f) => f,
        Err(e) => return e[0].msg.clone(),
    };
    let made = film.stage(0, Cache::default()).and_then(|mut s| s.scene(0).map(|_| ()));
    made.err().unwrap_or_else(|| panic!("nothing is wrong with {src}"))[0].msg.clone()
}

#[test]
fn outlines_are_carried_along_and_become_others() {
    use std::f32::consts::PI;
    for (src, want) in [
        ("sweep 0,0 2,0 2,1 0,1 0,0,0 9,0,0 9,5,0", 2.0 * (8.5 + 4.5)),
        // A frame, with its corners cut across.
        ("sweep -.5,-.5 .5,-.5 .5,.5 -.5,.5 0,1,0 20,1,0 20,1,10 0,1,10 0,1,0", 60.0),
        ("sweep -1,-1 1,-1 1,1 -1,1 cos(u*3.14159)*9,sin(u*3.14159)*9,0 hole .5", (4.0 - PI * 0.25) * 9.0 * PI),
        // Whoever goes around by a formula comes back only nearly.
        ("sweep -1,-1 1,-1 1,1 -1,1 9*cos(u*tau),0,9*sin(u*tau)", 4.0 * 9.0 * 2.0 * PI),
        // Twice as large at its end.
        ("sweep -1,-1 1,-1 1,1 -1,1 0,0,0 0,6,0,2", 6.0 / 3.0 * (4.0 + 16.0 + 8.0)),
        ("loft -2,0,-2 2,0,-2 2,0,2 -2,0,2 -1,3,-1 1,3,-1 1,3,1 -1,3,1", 28.0),
        ("loft -2,0,-2 2,0,-2 2,0,2 -2,0,2 cos(u*6.28319)*1.5,3,sin(u*6.28319)*1.5", 16.0 + PI * 2.25 + 12.0),
        ("loft cos(u*6.28319),0,sin(u*6.28319) 0,3,0", PI),
        ("hull -1,0,-1 1,0,-1 1,0,1 -1,0,1 0,3,0 0,1,0", 4.0),
        ("hull\n  ball 1\n  ball 1 at 5,0", PI * (4.0 / 3.0 + 5.0)),
        ("hull 0,9,0\n  cyl 3 .01 round 0", PI * 9.0 * 3.0),
    ] {
        let m = whole(src);
        assert!(closed(&m), "{src} has a gap");
        assert!((volume(&m) / want - 1.0).abs() < 0.012, "{src}: {} instead of {want}", volume(&m));
    }
    // One that is smooth runs through the points of its way.
    let b = whole("sweep -.1,-.1 .1,-.1 .1,.1 -.1,.1 smooth 0,0,0 5,5,0 10,0,0").bounds();
    assert!((b.hi.y - 5.1).abs() < 0.02, "{b:?}");
    assert!(fault("sweep 0,0 2,0 2,1").contains("its way"));
    assert!(fault("sweep 0,0 2,0 2,1 3,3,3 3,3,3").contains("its way"));
    for way in ["9,0,1 0,0,1", "0,0,0"] {
        assert!(fault(&format!("sweep -3,-1 3,-1 3,1 -3,1 0,0,0 9,0,0 {way}")).contains("more tightly"));
    }
    assert!(fault("loft 0,0,0 1,0,0 1,0,1").contains("outline to outline"));
    assert!(fault("loft 0,0,0 2,0,2 2,0,0 0,0,2 0,3,0").contains("crosses itself"));
    assert!(fault("hull 0,0,0 1,0,0 0,0,1").contains("one plane"));
    // It is made of what the first of the things is made of.
    let of = |src: &str| items(src)[0].materials[0].name.clone();
    assert_eq!((of("hull\n  ball 1 steel\n  ball 1 at 5,0"), of("hull wax\n  ball 1\n  ball 1 at 5,0")), ("steel".into(), "wax".into()));
}

#[test]
fn a_thing_is_twisted_bent_and_tapered_as_a_whole() {
    use std::f32::consts::FRAC_PI_2;
    for (src, want) in [
        ("box 2,10,1 round 0 twist 180", 20.0),
        ("box 2,10,1 round 0 bend 90", 20.0),
        ("box 2,10,1 round 0 taper 50%", 20.0 * 1.75 / 3.0),
        // One after the other, and whatever it is.
        ("group taper .5 twist 90\n  box 2,5,1 round 0\n  box 2,5,1 round 0 at 0,5,0", 20.0 * 1.75 / 3.0),
        ("def post h=10 : steel\n  box 2,h,1 round 0\npost twist 60 scale 2", 160.0),
        ("row 3 gap 4 box 2,10,1 round 0 bend 30", 60.0),
    ] {
        let m = whole(src);
        assert!(closed(&m) && (volume(&m) / want - 1.0).abs() < 5e-3, "{src}: {} instead of {want}", volume(&m));
    }
    // It leans to the right along an arc as long as it was high.
    let b = whole("cyl 1 10 round 0 bend 90").bounds();
    let r = 10.0 / FRAC_PI_2;
    assert!((b.hi.x - r).abs() < 0.02 && (b.hi.y - r - 1.0).abs() < 0.02, "{b:?}");
    // What something is made of may have a setting of that name.
    let strap = items("mat strap taper=.02 : leather\n  color = (taper,0,0)\nbox 9 strap taper .5");
    assert_eq!(strap[0].shape.mesh.bounds().size(), items("mat strap taper=.02 : leather\n  color = (taper,0,0)\nbox 9 strap")[0].shape.mesh.bounds().size());
    assert!(fault("box 20,10,1 bend 90").contains("so far"));
    assert!(fault("sheet 9,9 twist 90").contains("lies flat"));
    assert!(fault("box 9 taper -1").contains("taper takes"));
    assert!(fault("box 9 twist 3cm").contains("degrees"));
}

#[test]
fn a_thing_is_made_hollow_with_a_wall_as_thick_as_said() {
    use std::f32::consts::PI;
    let tray = |w: f32| 200.0 - (10.0 - 2.0 * w) * (5.0 - w) * (4.0 - 2.0 * w);
    for (src, want, triangles) in [
        ("box 10,5,4 round 0 hollow 5mm", 200.0 - 9.0 * 4.0 * 3.0, 24),
        ("box 10,5,4 round 0 hollow 5mm open", tray(0.5), 28),
        ("cyl 3 8 round 0 hollow 2mm open", PI * (9.0 * 8.0 - 2.8f32.powi(2) * 7.8), 1100),
        ("cyl 3 8 round 0 hole 1 hollow 2mm", PI * (8.0 * 8.0 - (2.8f32.powi(2) - 1.44) * 7.6), 2100),
        // Its size comes after that, and the wall stays as it is.
        ("box 5,2.5,2 round 0 hollow 5mm open scale 2", tray(0.5), 28),
        ("box 5,2.5,2 round 0 hollow 5mm open tall 5 turn 30", tray(0.5), 28),
        // Whatever it is: a taller part alone is open, what is too thin stays.
        ("group hollow 5mm open\n  box 10,5,4 round 0\n  box 1,3,.8 round 0 at 20", tray(0.5) + 2.4, 40),
        ("def bin open=off : steel\n  box 10,5,4 round 0 hollow 5mm open\nbin\nbin open at 20", 92.0 + tray(0.5), 52),
        ("row 3 gap 4 box 10,5,4 round 0 hollow 5mm", 3.0 * 92.0, 72),
    ] {
        let m = whole(src);
        assert!(closed(&m) && (volume(&m) / want - 1.0).abs() < 0.01, "{src}: {} instead of {want}", volume(&m));
        assert!(m.tri.len() <= triangles, "{src}: {} triangles", m.tri.len());
    }
    assert!(fault("box 9 hollow 5").contains("deeper than the wall"));
    assert!(fault("box 9 hollow 0").contains("thickness of the wall"));
    assert!(fault("box 9 hollow 20deg").contains("a length"));
    assert!(fault("ball 3 hollow 2mm open").contains("level top"));
    assert!(fault("sheet 9,9 hollow 2mm").contains("closed all round"));
    assert!(fault("bulb 1 hollow 2mm").contains("what is solid"));
}

#[test]
fn a_thing_is_halved_and_mirrored() {
    use std::f32::consts::PI;
    for (src, want, lo, hi) in [
        // What lies in front is gone, and what lies to the right.
        ("box 4,2,6 round 0 halved", 24.0, v3(-2.0, 0.0, -3.0), v3(2.0, 2.0, 0.0)),
        ("box 4,2,6 round 0 halved 90", 24.0, v3(-2.0, 0.0, -3.0), v3(0.0, 2.0, 3.0)),
        ("box 4,2,6 round 0 cut in half turn 180", 24.0, v3(-2.0, 0.0, 0.0), v3(2.0, 2.0, 3.0)),
        // Beside its axis it is parted through its middle.
        ("extrude 5,1 9,1 9,7 5,7 height 2 round 0 halved", 24.0, v3(5.0, 0.0, 1.0), v3(9.0, 2.0, 4.0)),
        // The wall shows, and all that is in it is cut as well.
        ("cyl 3 8 round 0 hollow 2mm open halved", PI * (9.0 * 8.0 - 2.8f32.powi(2) * 7.8) / 2.0, v3(-3.0, 0.0, -3.0), v3(3.0, 8.0, 0.0)),
        ("group halved\n  box 4,2,6 round 0\n  box 1,1,1 round 0 at 0,2,2\n  box 1,1,1 round 0 at 0,2,-2", 25.0, v3(-2.0, 0.0, -3.0), v3(2.0, 3.0, 0.0)),
        // Left becomes right, or front back.
        ("extrude 0,0 4,0 0,3 height 2 round 0 mirrored", 12.0, v3(-4.0, 0.0, 0.0), v3(0.0, 2.0, 3.0)),
        ("extrude 0,0 4,0 0,3 height 2 round 0 mirrored 0", 12.0, v3(0.0, 0.0, -3.0), v3(4.0, 2.0, 0.0)),
    ] {
        let m = whole(src);
        assert!(closed(&m) && (volume(&m) / want - 1.0).abs() < 5e-3, "{src}: {} instead of {want}", volume(&m));
        let b = m.bounds();
        assert!((b.lo - lo).len() < 1e-3 && (b.hi - hi).len() < 1e-3, "{src}: {b:?}");
    }
    // A mere sheet is cut, but there is nothing to be closed.
    assert!((whole("sheet 4,6 halved").bounds().size().z - 3.0).abs() < 1e-3);
    assert!(fault("bulb 1 halved").contains("what is solid"));
    assert!(fault("box 9 halved 3cm").contains("degrees"));
}

/// Small things are looked at from closer than large ones. Nor is anything much
/// finer than it need be.
#[test]
fn what_is_round_shows_no_corners_where_it_fills_the_picture() {
    use std::f32::consts::{PI, TAU};
    let sides = |src: &str, r: f32| {
        let m = whole(src);
        let rim = m.p.iter().filter(|p| p.x.hypot(p.z) > 0.9999 * r).map(|p| (p.z.atan2(p.x).rem_euclid(TAU) * 1e4).round() as i32 % 62832);
        rim.collect::<std::collections::BTreeSet<_>>().len()
    };
    for (src, r) in [("ball .3", 0.3), ("cyl .3 .3", 0.3), ("lathe 0,0 .3,0 .3,.2 0,.2", 0.3), ("cyl .05 .1", 0.05), ("cyl 2 1", 2.0)] {
        let off = 1.0 - (PI / sides(src, r) as f32).cos();
        // About half of one of a thousand rows.
        assert!((2e-4..1e-3).contains(&off), "{src}: {} sides", sides(src, r));
    }
}

#[test]
fn warping_a_primitive_moves_its_points() {
    let i = items("box 10,1,2 warp (p.x,p.y+.02*p.x*p.x,p.z)");
    let b = i[0].shape.mesh.bounds();
    assert!((b.hi.y - 1.5).abs() < 0.02 && b.lo.y.abs() < 1e-3, "{b:?}");
}

#[test]
fn covering_sets_copies_on_all_sides_and_presses_them_in() {
    let src = |press: &str| format!("def berry : matte\n  ball 2\n    cover 60 spiral {press} ball .1 seg 32 steel\nberry");
    let (plain, pressed) = (items(&src("")), items(&src("press .2")));
    let (a, b) = (&plain[0].shape.mesh, &pressed[0].shape.mesh);
    let studs = |m: &Mesh| {
        let own = (0..m.tri.len()).filter(|&t| m.slot_of(t) == 1).map(|t| m.p[m.tri[t][0] as usize]);
        own.collect::<Vec<_>>()
    };
    for side in [-1.0, 1.0] {
        assert!(studs(a).iter().any(|p| p.x * side > 1.8) && studs(a).iter().any(|p| (p.y - 2.0) * side > 1.8));
    }
    assert!(volume(b) < volume(a) - 0.1, "{} vs {}", volume(b), volume(a));
}

/// Fur on a lid that closes: where it goes depends on the shape below, which is another in
/// every frame, and so is the part that is to be covered.
#[test]
fn what_covers_a_changing_shape_stays_where_it_grows() {
    let form = "k = 1-.2*t\nb = solid 9,9,9 len(p-(0,4.5,0))-3.5*k\ncover 400 ball .05 on b gap -.2";
    for limit in ["", "where p.y-4.5+k"] {
        let film = Film::compile(&format!("{form} {limit}\nvoid\nshot 2s on b")).unwrap_or_else(|e| panic!("{e:?}"));
        let mut stage = film.stage(0, Cache::default()).unwrap_or_else(|e| panic!("{e:?}"));
        let mut hairs = |frame: usize| -> Vec<(V3, V3)> {
            let all = stage.scene(frame).unwrap_or_else(|e| panic!("{e:?}")).items;
            let small = all.iter().filter(|i| i.shape.mesh.bounds().size().x < 0.5);
            let at = |i: &em_scene::Item, k: usize| i.xf[k].point(i.shape.mesh.bounds().center());
            small.map(|i| (at(i, 0), at(i, i.xf.len() - 1))).collect()
        };
        let all = hairs(12);
        assert!(all.len() > 390, "{}", all.len());
        let smeared = all.iter().filter(|(open, close)| (*close - *open).len() > 0.05).count();
        assert!(smeared < 12, "{smeared} of {} jump while the shutter is open", all.len());
        for (p, _) in hairs(36) {
            let r = (p - v3(0.0, 4.5, 0.0)).len();
            assert!((r - 3.5 * 0.7).abs() < 0.12, "{r}");
        }
    }
}

/// A nose grows on a face: what stands on the cheeks has nothing to do with it.
#[test]
fn what_covers_a_shape_stays_where_nothing_changes() {
    let src = "b = solid 9,9,16 min(len(p-(0,4.5,0))-3,max(len((p.x,p.y-4.5,0))-.6,abs(p.z-2.5-2*t)-1))\ncover 900 ball .05 on b gap -.2\nvoid\nshot 2s on b";
    let film = Film::compile(src).unwrap_or_else(|e| panic!("{e:?}"));
    let mut stage = film.stage(0, Cache::default()).unwrap_or_else(|e| panic!("{e:?}"));
    let mut moved = [0, 0];
    for frame in [6, 20, 34] {
        let all = stage.scene(frame).unwrap_or_else(|e| panic!("{e:?}")).items;
        for i in all.iter().filter(|i| i.shape.mesh.bounds().size().x < 0.5) {
            let [open, close] = [0, i.xf.len() - 1].map(|k| i.xf[k].point(i.shape.mesh.bounds().center()));
            if open.z < 2.0 {
                moved[((close - open).len() > 0.02) as usize] += 1;
            }
        }
    }
    assert!(moved[0] > 1500 && moved[1] * 40 < moved[0], "{moved:?}");
}

/// Grown `fur` on a shape where one bulge changes leaves still cheeks completely rooted.
#[test]
fn fur_stays_where_nothing_changes() {
    let src = "b = solid 9,9,16 min(len(p-(0,4.5,0))-3,max(len((p.x,p.y-4.5,0))-.6,abs(p.z-2.5-2*t)-1))\nfur count 900 on b length .2\nvoid\nshot 2s on b";
    let film = Film::compile(src).unwrap_or_else(|e| panic!("{e:?}"));
    let mut stage = film.stage(0, Cache::default()).unwrap_or_else(|e| panic!("{e:?}"));
    let mut moved = [0, 0];
    for frame in [6, 20, 34] {
        let sc = stage.scene(frame).unwrap_or_else(|e| panic!("{e:?}"));
        let coat = sc.items.iter().find(|i| i.shape.strands.is_some()).expect("fur");
        let s = coat.shape.strands.as_ref().unwrap();
        for (k, m) in s.meta.iter().enumerate() {
            if m.root.z < 2.0 {
                let d = s.motion.get(s.starts[k] as usize).map_or(0.0, |v| v.len());
                moved[(d > 0.02) as usize] += 1;
            }
        }
    }
    assert!(moved[0] > 1200 && moved[1] * 40 < moved[0], "{moved:?}");
}

/// Grown `fur` on a changing `solid` stays rooted to the moving skin without
/// jumping across the shutter interval, both over the whole body and under `where`.
#[test]
fn fur_on_a_changing_shape_stays_where_it_grows() {
    let form = "k = 1-.2*t\nb = solid 9,9,9 len(p-(0,4.5,0))-3.5*k\nfur count 600 on b length .25";
    for limit in ["", "where p.y-4.5+k"] {
        let film = Film::compile(&format!("{form} {limit}\nvoid\nshot 2s on b")).unwrap_or_else(|e| panic!("{e:?}"));
        let mut stage = film.stage(0, Cache::default()).unwrap_or_else(|e| panic!("{e:?}"));
        let sc12 = stage.scene(12).unwrap_or_else(|e| panic!("{e:?}"));
        let coat12 = sc12.items.iter().find(|i| i.shape.strands.is_some()).expect("fur item");
        let s12 = coat12.shape.strands.as_ref().unwrap();
        assert!(s12.meta.len() > 300, "got {} strands", s12.meta.len());
        assert!(!s12.motion.is_empty(), "expected smooth shutter motion on shrinking ball");
        let smeared = s12.starts[..s12.meta.len()].iter().filter(|&&v0| s12.motion[v0 as usize].len() > 0.05).count();
        assert!(smeared < 12, "{smeared} of {} strands jump while shutter is open", s12.meta.len());
        let sc36 = stage.scene(36).unwrap_or_else(|e| panic!("{e:?}"));
        let coat36 = sc36.items.iter().find(|i| i.shape.strands.is_some()).expect("fur item");
        let s36 = coat36.shape.strands.as_ref().unwrap();
        assert!(s36.meta.len() > 250, "got {} strands at frame 36", s36.meta.len());
        for m in &s36.meta {
            let p = coat36.xf[0].point(m.root);
            let r = (p - v3(0.0, 4.5, 0.0)).len();
            assert!((r - 3.5 * 0.7).abs() < 0.12, "root drifted off shrunk surface: r={r}");
        }
    }
}

/// When a timed lid stays still while only another part (such as an eyeball)
/// moves, both the lid solid and its grown fur coat are reused without rebuild.
#[test]
fn fur_is_reused_when_only_other_things_move() {
    let src = "\
def lid_part lid=1
  ring = solid 4,4,2 max(len(p-(0,2,0))-1.5,abs(p.y-2)-.8*lid)
    fur count 400 length .2
void
shot 3s from 0,2,12 on 0,2,0
  lids = 1-.8*ease(2.0,2.5)
  lid_part lid lids
  ball .5 at sin(t*4),2,0
";
    let film = Film::compile(src).unwrap_or_else(|e| panic!("{e:?}"));
    let mut stage = film.stage(0, Cache::default()).unwrap_or_else(|e| panic!("{e:?}"));
    let fur_shape = |scene: &em_scene::Scene| {
        scene.items.iter().find(|i| i.shape.strands.is_some()).expect("fur").shape.clone()
    };
    let f0 = fur_shape(&stage.scene(0).unwrap());
    let f1 = fur_shape(&stage.scene(1).unwrap());
    let f2 = fur_shape(&stage.scene(2).unwrap());
    assert!(Arc::ptr_eq(&f0, &f1) && Arc::ptr_eq(&f1, &f2), "still-lid fur must reuse the exact cached shape");
    let f54 = fur_shape(&stage.scene(54).unwrap());
    assert!(!Arc::ptr_eq(&f0, &f54), "moving-lid frame must rebuild fur");
    assert!(!f54.strands.as_ref().unwrap().motion.is_empty(), "moving-lid fur must have shutter motion");
}

#[test]
fn shapes_and_materials_are_shared_between_copies() {
    let i = items("row 5 ball 2 matte color=red");
    assert_eq!(i.len(), 5);
    assert!(i.iter().all(|x| Arc::ptr_eq(&x.shape, &i[0].shape) && Arc::ptr_eq(&x.materials[0], &i[0].materials[0])));
}

#[test]
fn copies_of_a_kind_share_their_shapes() {
    let i = items("def stone kinds=3 : granite\n  ball 1..2\n    cover 5 ball .3 steel\nrow 20 stone");
    let mut kinds: Vec<*const em_geo::Shape> = i.iter().map(|x| Arc::as_ptr(&x.shape)).collect();
    kinds.sort();
    kinds.dedup();
    assert_eq!((i.len(), kinds.len()), (20, 3));
    assert!(i.iter().enumerate().all(|(k, x)| i[..k].iter().all(|y| y.id != x.id)), "every copy has its own id");
}

#[test]
fn a_definition_hands_its_parameters_on() {
    let color = |src: &str| {
        let i = items(&format!("mat skin ripe=0 : matte\n  color = (ripe,0,0)\ndef fig ripe=.2 : skin\n  ball ripe*0+1 ripe ripe clean\n{src}"));
        i[0].materials[0].program.eval_points(&[em_base::V3::ZERO], 0.0)[0]
    };
    assert_eq!((color("fig"), color("fig ripe .7")), (0.2, 0.7));
}

#[test]
fn grain_runs_along_a_part_however_it_stands_in_the_object() {
    let rings = "mat rings : matte clean\n  color = gray(step(.5,fract(grain.x)))\n";
    let i = items(&format!("{rings}def frame : rings\n  box 30,2,4\n  box 30,2,4 tilt 0,90 at 9,0,9\nframe"));
    assert_eq!((i.len(), i[0].materials.len()), (1, 2), "one mesh, two directions");
    // Does the colour change on the way from the middle along each axis?
    let changes = |m: &em_scene::Material| {
        [V3::X, V3::Y, V3::Z].map(|axis| {
            let red = m.slots.iter().position(|s| *s == em_scene::Slot::ColorR).unwrap();
            let c = m.program.eval(2, |i, k| em_field::at_point(i, axis * (0.2 + 0.5 * k as f32), 0.0)).swap_remove(red);
            c[0] != c[1]
        })
    };
    assert_eq!(changes(&i[0].materials[0]), [true, false, false]);
    assert_eq!(changes(&i[0].materials[1]), [false, true, false]);
}

/// `solid 4,4,4 A B cut C D` is what lies within A and within B, less what lies
/// within both C and D.
#[test]
fn a_solid_heeds_all_its_expressions() {
    let of = |words: &str| {
        let m = items(&format!("solid 4,4,4 {words}"))[0].shape.mesh.clone();
        (m.bounds().size(), m.tri.len())
    };
    let (size, n) = of("len(p.x,p.z)-1.5 p.y-2");
    assert!((size.y - 2.0).abs() < 0.02 && (size.x - 3.0).abs() < 0.02, "{size:?}");
    assert_eq!((size, n), of("(len(p.x,p.z)-1.5,p.y-2)"));
    assert_eq!(of("len(p)-1.5 cut p.x-.5 p.z res .1"), of("len(p)-1.5 cut (p.x-.5,p.z) res .1"));
}

/// A formula over points may divide by zero at some of them.
#[test]
fn a_formula_may_come_to_no_number_at_a_point() {
    for thing in [
        "height 20,20 1/p.x", "height 20,20 1/len(p)", "solid 9,9,9 len(p-(0,4,0))-3-.1/len(p-(0,4,0))", "solid 9,9,9 len(p)-4 cut 1/p.x",
        "box 9 warp (p.x/len(p.x,p.z)*4,p.y,p.z)", "mat odd : stone\n  displace = 1/p.x\nbox 9 odd", "land 100/p.x stone\nball 3", "sow ball 1 every 90 where 1/p.x to 9m\nland stone",
    ] {
        let items = items(thing);
        let all = items.iter().flat_map(|i| i.shape.mesh.p.iter().chain(&i.shape.mesh.n));
        assert!(!items.is_empty() && all.into_iter().all(|v| v.is_finite()), "{thing}");
        assert!(items.iter().all(|i| i.shape.bounds().size().max_comp() <= 2e7), "{thing}");
    }
}

/// What is too small to be seen at a glance is left out, but not what is wrong with it. And a formula that comes to no number at a
/// point is no worse there than in a film.
#[test]
fn a_glance_tells_the_faults_of_a_film() {
    let square = "extrude 0,0 9,0 9,9 0,9 height";
    for thing in [
        &format!("{square} .3 round .2"), &format!("{square} 2 round .3 hole 1,4,.8"), &format!("{square} 2 round .1 hole .6,4,.5"), &format!("{square} .3 round .1"),
        "extrude 0,0 .3,0 .3,9 0,9 height 1 corner .2", "box 9,.3,9 round .2", "cyl 3 .3 round .2", "cyl 3 2 round .1 hole 2.95", "cog 12 3 1 round .3", "cog 12 3 1 hole 2.9",
        "tube 0,0,0 9,0,0 seg 2", "solid 9,9,9 len(p)-4 res .0001", "solid 9,9,9 len(p)+4", "height 9,9 p.x res .0001", "height 9,9 1/0", "def none\n  if 0\n    ball 1\ntable oak\n  none", "ball 9 warp (p.x/0,p.y,p.z)",
        "height 20,20 1/p.x", "solid 9,9,9 len(p-(0,4,0))-3-.1/len(p-(0,4,0))", "box 9 warp (p.x/len(p.x,p.z)*4,p.y,p.z)", "mat odd : stone\n  displace = 1/p.x\nbox 9 odd",
        "cut\n  ball 5\n  ball 1 at 0,9.99,0", "cut\n  ball 5\n  ball .5 at 4.4,8.9,4.4", "cut\n  cyl .1 5\n  ball 1 at 1.05,0,0", "join\n  ball 5\n  ball 5 at 9.99", "join\n  ball 5\n  ball 5 at 11", "cut\n  sheet 9,9\n  ball 1 at 0,-1,0",
    ] {
        let film = Film::compile(&format!("{thing}\nvoid")).unwrap_or_else(|e| panic!("{thing}: {e:?}"));
        let made = film.stage(0, Cache::default()).and_then(|mut s| s.scene(0)).map(|s| s.items);
        let glanced = film.shapes(0, 0.0, &mut Cache::default(), |_| |_: &Aabb| 0.5).map(|s| s.scene.items);
        match (made, glanced) {
            (Err(told), Err(also)) => assert_eq!(format!("{told:?}"), format!("{also:?}"), "{thing}"),
            (Ok(_), Ok(items)) => {
                assert!(items.iter().flat_map(|i| &i.shape.mesh.p).all(|v| v.is_finite()), "{thing}");
            }
            (made, _) => panic!("{thing}: one of them refuses it, and the film {}", if made.is_ok() { "does not" } else { "does" }),
        }
    }
}

/// From a point to a triangle.
fn gap(p: V3, [a, b, c]: [V3; 3]) -> f32 {
    let side = |a: V3, b: V3| {
        let d = b - a;
        (p - a - d * ((p - a).dot(d) / d.len2().max(1e-12)).clamp(0.0, 1.0)).len()
    };
    let n = (b - a).cross(c - a);
    let over = [(a, b), (b, c), (c, a)].iter().all(|(a, b)| (*b - *a).cross(p - *a).dot(n) >= 0.0);
    if over && n.len2() > 1e-12 { ((p - a).dot(n) / n.len()).abs() } else { side(a, b).min(side(b, c)).min(side(c, a)) }
}

/// What is made for one look has far fewer triangles, and hardly one of them is
/// farther from where it belongs than that look allows.
#[test]
fn a_shape_is_as_coarse_as_one_may_make_it() {
    let most = 0.05;
    for (src, times) in [
        ("box 8,5,6 round 1", 1.0),
        ("cyl 3,8 top 4 round .3", 1.0),
        ("lathe smooth 0,0 3,0 4,2 2.5,6 3,8 0,8", 2.0),
        ("extrude smooth 0,0 8,0 8,5 4,9 0,5 height 2 round .3 hole 4,4,1", 2.0),
        ("tube 0,0,0 5,4,0 9,0,3 radius .8", 2.0),
        ("height 20,20 sin(p.x*.5)*2", 1.0),
        ("solid 8,8,8 len(p-(0,4,0))-3.5", 1.1),
        // Where a dent should be is not told as exactly.
        ("box 2,10,2 warp (p.x+sin(p.y*.3)*2,p.y,p.z)", 4.0),
        ("mat lumpy : clay\n  displace = noise(p*.6)*.6\nball 4 lumpy", 4.0),
    ] {
        let film = Film::compile(&format!("{src}\nvoid")).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        let fine = &items(src)[0].shape.mesh;
        let few = film.shapes(0, 0.0, &mut Cache::default(), |_| |_: &Aabb| most).unwrap().scene;
        let few = &few.items[0].shape.mesh;
        assert!(few.tri.len() * 2 < fine.tri.len(), "{src}: {} of {}", few.tri.len(), fine.tri.len());
        let off = |p: &V3| (0..few.tri.len()).map(|t| gap(*p, few.corners(t, 0.0))).fold(f32::MAX, f32::min);
        let worst = fine.p.iter().step_by(fine.p.len() / 500 + 1).map(off).fold(0.0, f32::max);
        assert!(worst < 1.05 * times * most, "{src}: {worst} off, {} of {} triangles", few.tri.len(), fine.tri.len());
    }
}

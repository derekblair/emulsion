//! Leaves and bushes in light wind move smoothly, not with frame-to-frame flicker.

use em_base::v3;
use em_geo::{Placed, Ray, World};
use em_lang::{Cache, Film};
use em_scene::Scene;

const W: usize = 320;
const H: usize = 180;

/// Separable Gaussian blur of a single-channel image with standard deviation `sigma` pixels.
fn blur(img: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let rad = (sigma * 3.0).ceil() as isize;
    let k: Vec<f32> = (-rad..=rad).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let sum: f32 = k.iter().sum();
    let k: Vec<f32> = k.into_iter().map(|v| v / sum).collect();
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (j, &wt) in k.iter().enumerate() {
                let xx = (x as isize + j as isize - rad).clamp(0, w as isize - 1) as usize;
                acc += img[y * w + xx] * wt;
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (j, &wt) in k.iter().enumerate() {
                let yy = (y as isize + j as isize - rad).clamp(0, h as isize - 1) as usize;
                acc += tmp[yy * w + x] * wt;
            }
            out[y * w + x] = acc;
        }
    }
    out
}

/// Mean absolute difference in 0..255 luma between frames `lag` apart.
fn mad(frames: &[Vec<f32>], lag: usize) -> f32 {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for i in lag..frames.len() {
        for (&a, &b) in frames[i].iter().zip(&frames[i - lag]) {
            sum += (a - b).abs() as f64;
            n += 1;
        }
    }
    (sum / n as f64) as f32
}

/// Noise-free direct-lit 2x2 supersampled raycast of `scene` into 0..255 sRGB luma.
/// Because there is zero Monte Carlo noise, any frame-to-frame difference comes
/// purely from geometry motion (leaves, twigs, branches).
fn trace_luma(scene: &Scene) -> Vec<f32> {
    let placed: Vec<Placed> = scene.items.iter().map(|i| Placed::new(i.shape.clone(), i.xf[0], i.xf[1])).collect();
    let world = World::new(placed);
    let cam = &scene.camera;
    let xf = cam.xf[0];
    let half_w = cam.half_width();
    let half_h = half_w * H as f32 / W as f32;
    let sun = v3(0.55, 0.72, 0.42).norm();
    let mut img = vec![0.0f32; W * H];
    for y in 0..H {
        for x in 0..W {
            let mut sum = 0.0f32;
            for sy in 0..2 {
                for sx in 0..2 {
                    let u = ((x as f32 + (sx as f32 + 0.5) * 0.5) / W as f32 * 2.0 - 1.0) * half_w;
                    let v = (1.0 - (y as f32 + (sy as f32 + 0.5) * 0.5) / H as f32 * 2.0) * half_h;
                    let d = xf.vector(v3(u, v, -1.0)).norm();
                    let h = world.hit(Ray { o: xf.o, d, tmin: 1e-3, tmax: f32::INFINITY }, 0.5);
                    let lum = if h.item != em_geo::Hit::NONE {
                        // Two-sided leaf shading (direct + translucent sun + sky ambient), matching foliage contrast.
                        let it = &scene.items[h.item as usize];
                        let m = &it.shape.mesh;
                        let [i0, i1, i2] = m.tri[h.tri as usize];
                        let n_local = m.n[i0 as usize] * (1.0 - h.u - h.v) + m.n[i1 as usize] * h.u + m.n[i2 as usize] * h.v;
                        let n = it.xf[0].vector(n_local).norm();
                        let ndl = n.dot(sun);
                        let lit = ndl.max(0.0) * 0.65 + (-ndl).max(0.0) * 0.25 + (0.5 + 0.5 * n.y) * 0.25;
                        let alb = if it.materials.len() > 1 { 0.16f32 } else { 0.06f32 };
                        (alb * lit * 2.4).clamp(0.0, 1.0)
                    } else {
                        0.72f32 // bright clear sky backdrop
                    };
                    sum += lum;
                }
            }
            img[y * W + x] = (sum * 0.25).powf(1.0 / 2.2) * 255.0;
        }
    }
    img
}

/// A blurred bush with no `wind` statement (so LIGHT = 2.2 m/s blows) must
/// change smoothly from frame to frame, within the bound measured from real
/// wind films (0.19..0.65 / 255 after 40 px blur at 1080p) and without flicker.
#[test]
fn blurred_bush_at_light_wind_does_not_flicker() {
    // No `wind` statement: default LIGHT = 2.2 m/s.
    // Frames 72..120 (t = 3.0..5.0 s) cover a full active gust in the default wind field.
    let src = "\
ground moss #183323 bare
bush h 110 at 0,0,0
sun 35 right
sky clear
shot 5s 50mm f16 from 0,62,210 on 0,62,55 still
";
    let film = Film::compile(src).expect("compiles");
    let mut stage = film.stage(0, Cache::default()).expect("stages");
    let sharp: Vec<Vec<f32>> = (72..120).map(|f| trace_luma(&stage.scene(f).expect("frame"))).collect();

    // 40 px FWHM blur at 1080p scales to sigma = 2.83 px at 320x180.
    let blurred: Vec<Vec<f32>> = sharp.iter().map(|g| blur(g, W, H, 2.83)).collect();
    let d1 = mad(&blurred, 1);
    let d4 = mad(&blurred, 4);
    let ratio = d1 / d4.max(1e-6);

    // Real wind films after 40 px blur (24 fps): 0.19..0.65 / 255, ratio(1/4) = 0.28..0.41.
    // Before this fix, the same bush scored ~10.4 / 255 with ratio(1/4) = 1.06.
    assert!(d1 > 0.03, "blurred bush should still move in light wind, got d1={d1:.4}");
    assert!(d1 < 0.65, "blurred bush flickers too much at LIGHT: d1={d1:.3} (real spread 0.19..0.65), sharp_d1={:.3}", mad(&sharp, 1));
    assert!(ratio < 0.50, "blurred bush motion is not smooth across frames: d1/d4={ratio:.3} (d1={d1:.3}, d4={d4:.3})");
}

/// Two independent machines rendering different frame ranges of the same wind-blown
/// film must obtain bit-for-bit identical bent geometry for every overlapping frame.
#[test]
fn wind_motion_is_identical_across_independent_stages() {
    let src = "\
ground grass high 24 bare
bush h 110 at 0,0,0
daisy h 24 at 25,0,40
sun 35 right
sky clear
shot 4s 50mm f16 from 0,62,210 on 0,62,55 still
";
    let scene_at = |warm: &[usize], f: usize| {
        let film = Film::compile(src).expect("compiles");
        let mut stage = film.stage(0, Cache::default()).expect("stages");
        for &w in warm {
            let _ = stage.scene(w).expect("warmup");
        }
        stage.scene(f).expect("target")
    };
    for f in [48usize, 54, 59] {
        // Machine A renders sequentially from 45..=f; Machine B jumps straight to f.
        let a = scene_at(&(45..f).collect::<Vec<_>>(), f);
        let b = scene_at(&[], f);
        assert_eq!(a.items.len(), b.items.len());
        for (ia, ib) in a.items.iter().zip(&b.items) {
            assert_eq!(ia.xf, ib.xf, "frame {f} item {} xf differs", ia.id);
            assert_eq!(ia.shape.mesh.p, ib.shape.mesh.p, "frame {f} item {} p differs", ia.id);
            assert_eq!(ia.shape.mesh.n, ib.shape.mesh.n, "frame {f} item {} n differs", ia.id);
            assert_eq!(ia.shape.mesh.motion, ib.shape.mesh.motion, "frame {f} item {} motion differs", ia.id);
        }
    }
}

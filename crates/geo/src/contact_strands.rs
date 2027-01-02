//! Contact geometry reconstruction for strand-coat hits (split out of
//! `contact.rs` so each file stays focused and compact).

use crate::contact::{Contact, Corner};
use crate::strands::v3_pack;
use crate::world::{splat_xf, Hit, World};
use em_base::simd::LANES;
use em_base::{Fx8, Mx8, V3x8, Xf, V3};

struct StrandBuf {
    p_w: [V3; LANES],
    po: [V3; LANES],
    no: [V3; LANES],
    n_w: [V3; LANES],
    t_w: [V3; LANES],
    u: [f32; LANES],
    v: [f32; LANES],
    scales: [f32; LANES],
    hair_r: [f32; LANES],
    strand_id: [f32; LANES],
}

impl World {
    #[inline(always)]
    fn fill_strand_lane(&self, h: &Hit, t: f32, l: usize, buf: &mut StrandBuf) -> bool {
        let it = &self.items[h.item as usize];
        let Some(strands) = it.shape.strands.as_deref() else { return false };
        let si = self.hot[h.item as usize].index.as_deref().and_then(|ix| ix.strands.as_ref()).expect("strand index");
        let sh = si.sample_hit(strands, h.tri, h.u, h.v, t);
        let xf = it.at(t);
        buf.p_w[l] = xf.point(sh.p_hit);
        buf.po[l] = sh.root;
        buf.no[l] = sh.n;
        buf.n_w[l] = it.inv_at(t).normal_by_inverse(sh.n).norm();
        buf.t_w[l] = xf.vector(sh.tangent).norm();
        buf.u[l] = sh.u_hair;
        buf.v[l] = sh.guard;
        buf.scales[l] = it.scale;
        buf.hair_r[l] = sh.radius * it.scale;
        buf.strand_id[l] = sh.seed;
        true
    }

    /// Reconstruct contact geometry when one or more lanes hit a strand coat.
    /// Triangle lanes (if mixed) reuse `World::contact_mesh` directly to avoid
    /// duplicating triangle interpolation.
    #[inline(never)]
    pub(crate) fn contact_strands(&self, hits: [&Hit; LANES], s: Fx8) -> Contact {
        let times = s.to_array();
        let mut buf = StrandBuf {
            p_w: [V3::ZERO; LANES],
            po: [V3::ZERO; LANES],
            no: [V3::Y; LANES],
            n_w: [V3::Y; LANES],
            t_w: [V3::X; LANES],
            u: [0.0; LANES],
            v: [0.0; LANES],
            scales: [1.0; LANES],
            hair_r: [0.0; LANES],
            strand_id: [0.0; LANES],
        };
        let (mut bits, mut tri0) = (0u32, None);
        for l in 0..LANES {
            if self.fill_strand_lane(hits[l], times[l], l, &mut buf) {
                bits |= 1 << l;
            } else if tri0.is_none() {
                tri0 = Some(l);
            }
        }
        let (p8, po8, no8, n8, t8) = (v3_pack(&buf.p_w), v3_pack(&buf.po), v3_pack(&buf.no), v3_pack(&buf.n_w), v3_pack(&buf.t_w));
        let (u8, v8, sc8, hr8, id8) = (
            Fx8::from_array(buf.u),
            Fx8::from_array(buf.v),
            Fx8::from_array(buf.scales),
            Fx8::from_array(buf.hair_r),
            Fx8::from_array(buf.strand_id),
        );
        let sm = Mx8::from_bits(bits);
        let Some(t0) = tri0 else {
            let c0 = Corner { p: po8, n: no8, uv: [u8, v8] };
            let c1 = Corner { p: po8, n: no8, uv: [hr8, id8] };
            let xf = splat_xf(&Xf::ID);
            return Contact {
                po: po8,
                no: no8,
                u: u8,
                v: v8,
                p: p8,
                ng: n8,
                n: n8,
                t: t8,
                scale: sc8,
                strand_bits: bits as u8,
                corners: [c0, c1, c0],
                normals: xf.normals(),
                xf,
            };
        };
        let tri_hits = std::array::from_fn(|l| if (bits & (1 << l)) != 0 { hits[t0] } else { hits[l] });
        let mut c = self.contact_mesh(tri_hits, s);
        c.po = V3x8::select(sm, po8, c.po);
        c.no = V3x8::select(sm, no8, c.no);
        c.u = sm.select(u8, c.u);
        c.v = sm.select(v8, c.v);
        c.p = V3x8::select(sm, p8, c.p);
        c.ng = V3x8::select(sm, n8, c.ng);
        c.n = V3x8::select(sm, n8, c.n);
        c.t = V3x8::select(sm, t8, c.t);
        c.scale = sm.select(sc8, c.scale);
        c.corners[1].uv[0] = sm.select(hr8, c.corners[1].uv[0]);
        c.corners[1].uv[1] = sm.select(id8, c.corners[1].uv[1]);
        c.strand_bits = bits as u8;
        c
    }
}

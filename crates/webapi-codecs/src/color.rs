//! `VideoColorSpace` y las conversiones de `copyTo`: de YUV a RGB, de sRGB a Display P3 y el orden
//! de los canales.

use crate::layout::{Format, Kind, Rect};
use rsm_js::{Runtime, Value};
use rsm_webapi_core::bind::*;
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::obj::ObjData;
use std::rc::Rc;

pub const PRIMARIES: [&str; 5] = ["bt709", "bt470bg", "smpte170m", "bt2020", "smpte432"];
pub const TRANSFERS: [&str; 6] = ["bt709", "smpte170m", "iec61966-2-1", "linear", "pq", "hlg"];
pub const MATRICES: [&str; 5] = ["rgb", "bt709", "bt470bg", "smpte170m", "bt2020-ncl"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColorSpace {
    pub primaries: Option<&'static str>,
    pub transfer: Option<&'static str>,
    pub matrix: Option<&'static str>,
    pub full_range: Option<bool>,
}

impl ColorSpace {
    /// El que Chrome pone a un bufer que no dice el suyo.
    pub fn default_for(f: &Format) -> ColorSpace {
        if f.is_rgb() {
            ColorSpace { primaries: Some("bt709"), transfer: Some("iec61966-2-1"), matrix: Some("rgb"), full_range: Some(true) }
        } else {
            ColorSpace { primaries: Some("bt709"), transfer: Some("bt709"), matrix: Some("bt709"), full_range: Some(false) }
        }
    }

    /// El diccionario `VideoColorSpaceInit`, en el orden de sus miembros.
    pub fn read(cx: &Cx, rt: &mut Runtime, v: Value, what: &str) -> Res<ColorSpace> {
        let mut out = ColorSpace::default();
        let full = dict_get(cx, rt, v, "fullRange")?;
        if !full.is_undefined() && !full.is_null() {
            out.full_range = Some(to_bool(rt, full));
        }
        for (name, list, ty) in [
            ("matrix", &MATRICES[..], "VideoMatrixCoefficients"),
            ("primaries", &PRIMARIES[..], "VideoColorPrimaries"),
            ("transfer", &TRANSFERS[..], "VideoTransferCharacteristics"),
        ] {
            let x = dict_get(cx, rt, v, name)?;
            if x.is_undefined() || x.is_null() {
                continue;
            }
            let s = crate::choice(cx, rt, x, list, what, ty)?;
            match name {
                "matrix" => out.matrix = Some(s),
                "primaries" => out.primaries = Some(s),
                _ => out.transfer = Some(s),
            }
        }
        Ok(out)
    }

    pub fn object(&self, cx: &Cx, rt: &mut Runtime) -> Res<Value> {
        cx.new_obj(rt, cx.c().get("VideoColorSpace"), ObjData::area_new(*self))
    }

    fn member(&self, rt: &mut Runtime, name: &str) -> Res<Value> {
        let s = match name {
            "fullRange" => return Ok(self.full_range.map_or(Value::NULL, Value::boolean)),
            "matrix" => self.matrix,
            "primaries" => self.primaries,
            _ => self.transfer,
        };
        match s {
            Some(s) => Ok(rt.string(s)?),
            None => Ok(Value::NULL),
        }
    }
}

const MEMBERS: [&str; 4] = ["fullRange", "matrix", "primaries", "transfer"];

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    let mut c = Cls::new(cx, "VideoColorSpace").ctor(|cx, rt, call| {
        let what = "construct 'VideoColorSpace'";
        let init = crate::dictionary(cx, rt, call.arg(0), what, "VideoColorSpaceInit")?;
        let cs = ColorSpace::read(cx, rt, init, what)?;
        cx.new_obj_for(rt, call, cx.c().get("VideoColorSpace"), ObjData::area_new(cs))
    });
    for name in MEMBERS {
        c = c.getter(name, move |cx, rt, call| crate::this::<ColorSpace>(cx, rt, call)?.member(rt, name));
    }
    c.method("toJSON", 0, |cx, rt, call| {
        let cs = crate::this::<ColorSpace>(cx, rt, call)?;
        let o = rt.object();
        for name in MEMBERS {
            let v = cs.member(rt, name)?;
            define(cx, rt, o, name, v)?;
        }
        Ok(o)
    })
    .obj(rt, reg);
}

/// Los coeficientes de YUV a RGB en coma fija de 16 bits, para muestras de `bits` bits.
struct Matrix {
    y_zero: i32,
    c_zero: i32,
    y: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
    shift: u32,
}

impl Matrix {
    fn new(cs: &ColorSpace, bits: u8) -> Matrix {
        // Sin matriz se supone BT.709; "rgb" sobre YUV no significa nada y Chrome usa BT.601.
        let (kr, kb) = match cs.matrix {
            Some("smpte170m" | "bt470bg" | "rgb") => (0.299, 0.114),
            Some("bt2020-ncl") => (0.2627, 0.0593),
            _ => (0.2126, 0.0722),
        };
        let kg = 1.0 - kr - kb;
        let full = cs.full_range == Some(true);
        let extra = u32::from(bits - 8);
        let (ys, cs_) = if full { (1.0, 1.0) } else { (255.0 / 219.0, 255.0 / 224.0) };
        let fix = |x: f64| (x * 65536.0).round() as i32;
        Matrix {
            y_zero: if full { 0 } else { 16 << extra },
            c_zero: 128 << extra,
            y: fix(ys),
            rv: fix(2.0 * (1.0 - kr) * cs_),
            gu: fix(2.0 * kb * (1.0 - kb) / kg * cs_),
            gv: fix(2.0 * kr * (1.0 - kr) / kg * cs_),
            bu: fix(2.0 * (1.0 - kb) * cs_),
            shift: 16 + extra,
        }
    }

    fn rgb(&self, y: i32, u: i32, v: i32) -> [u8; 3] {
        let y = i64::from(y - self.y_zero) * i64::from(self.y) + (1 << (self.shift - 1));
        let (u, v) = (i64::from(u - self.c_zero), i64::from(v - self.c_zero));
        let byte = |n: i64| (n >> self.shift).clamp(0, 255) as u8;
        [byte(y + v * i64::from(self.rv)), byte(y - u * i64::from(self.gu) - v * i64::from(self.gv)), byte(y + u * i64::from(self.bu))]
    }
}

/// El rectangulo `r` de un fotograma de `w`x`h` (planos sin huecos en `data`) como RGBA sin
/// huecos. `r` cabe en el fotograma y `data` tiene su tamano.
pub fn to_rgba(format: &Format, w: u32, h: u32, data: &[u8], r: Rect, cs: &ColorSpace) -> Vec<u8> {
    let mut out = vec![255u8; r.w as usize * r.h as usize * 4];
    let mut base = [0usize; 4];
    let mut stride = [0usize; 4];
    let mut at = 0;
    for (i, p) in format.planes.iter().enumerate().take(4) {
        base[i] = at;
        stride[i] = w.div_ceil(p.sub_x) as usize * p.bytes as usize;
        at += stride[i] * h.div_ceil(p.sub_y) as usize;
    }
    if data.len() < at {
        return out;
    }
    let wide = format.bits > 8;
    let sample = |i: usize, extra: usize| {
        if wide { i32::from(u16::from_le_bytes([data[i], data[i + 1]]) & ((1u16 << format.bits) - 1)) } else { i32::from(data[i + extra]) }
    };
    let bytes = if wide { 2 } else { 1 };
    let matrix = Matrix::new(cs, format.bits);
    for row in 0..r.h as usize {
        let y = r.y as usize + row;
        let line = &mut out[row * r.w as usize * 4..(row + 1) * r.w as usize * 4];
        match format.kind {
            Kind::Rgb { bgr, alpha } => {
                let from = y * stride[0] + r.x as usize * 4;
                for (d, s) in line.as_chunks_mut::<4>().0.iter_mut().zip(data[from..from + r.w as usize * 4].as_chunks::<4>().0) {
                    let (red, blue) = if bgr { (s[2], s[0]) } else { (s[0], s[2]) };
                    d.copy_from_slice(&[red, s[1], blue, if alpha { s[3] } else { 255 }]);
                }
            }
            Kind::Planar | Kind::Nv12 => {
                let c = format.planes[1];
                let cy = y / c.sub_y as usize;
                for (col, d) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let x = r.x as usize + col;
                    let cx = x / c.sub_x as usize;
                    let luma = sample(base[0] + y * stride[0] + x * bytes, 0);
                    let (u, v) = if format.kind == Kind::Nv12 {
                        let i = base[1] + cy * stride[1] + cx * 2;
                        (sample(i, 0), sample(i, 1))
                    } else {
                        (sample(base[1] + cy * stride[1] + cx * bytes, 0), sample(base[2] + cy * stride[2] + cx * bytes, 0))
                    };
                    d[..3].copy_from_slice(&matrix.rgb(luma, u, v));
                    if format.planes.len() == 4 {
                        let a = sample(base[3] + y * stride[3] + x * bytes, 0);
                        d[3] = (a >> (format.bits - 8)) as u8;
                    }
                }
            }
        }
    }
    out
}

/// sRGB a Display P3 (mismas funciones de transferencia, otros primarios), sobre RGBA.
pub fn srgb_to_p3(rgba: &mut [u8]) {
    let linear: Vec<f32> = (0..256)
        .map(|v| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        })
        .collect();
    let encode = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let e = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (e * 255.0).round() as u8
    };
    for p in rgba.as_chunks_mut::<4>().0 {
        let (r, g, b) = (linear[usize::from(p[0])], linear[usize::from(p[1])], linear[usize::from(p[2])]);
        p[0] = encode(0.822_462 * r + 0.177_538 * g);
        p[1] = encode(0.033_194 * r + 0.966_806 * g);
        p[2] = encode(0.017_083 * r + 0.072_397 * g + 0.910_52 * b);
    }
}

/// Deja RGBA en el orden y con el alfa de `dst`.
pub fn order_channels(rgba: &mut [u8], dst: &Format) {
    if let Kind::Rgb { bgr: true, .. } = dst.kind {
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(yuv: [u8; 3], cs: ColorSpace) -> [u8; 4] {
        let f = Format::by_name("I420").expect("I420");
        let data = [yuv[0], yuv[0], yuv[0], yuv[0], yuv[1], yuv[2]];
        let out = to_rgba(f, 2, 2, &data, Rect { x: 0, y: 0, w: 2, h: 2 }, &cs);
        [out[12], out[13], out[14], out[15]]
    }

    /// Valores de Chrome 159 (`copyTo` con `format: "RGBA"`). Su azul de BT.709 limitado sale de
    /// libyuv con el coeficiente recortado y difiere en hasta 2; aqui va la formula.
    #[test]
    fn yuv_matches_chrome() {
        let limited = ColorSpace::default_for(Format::by_name("I420").expect("I420"));
        assert_eq!(one([16, 128, 128], limited), [0, 0, 0, 255]);
        assert_eq!(one([235, 128, 128], limited), [255, 255, 255, 255]);
        assert_eq!(one([81, 90, 240], limited), [255, 24, 0, 255]);
        assert_eq!(one([145, 54, 34], limited), [0, 216, 0, 255]);
        let full = ColorSpace { matrix: Some("smpte170m"), full_range: Some(true), ..limited };
        assert_eq!(one([81, 90, 240], full), [238, 14, 14, 255]);
        assert_eq!(one([100, 100, 200], full), [201, 58, 50, 255]);
        let bt601 = ColorSpace { matrix: Some("smpte170m"), ..limited };
        assert_eq!(one([81, 90, 240], bt601), [254, 0, 0, 255]);
    }

    #[test]
    fn ten_bit_and_alpha_planes() {
        let f = Format::by_name("I420AP10").expect("I420AP10");
        let mut data = Vec::new();
        for v in [940u16, 940, 940, 940, 512, 512, 512, 512, 512, 512] {
            data.extend(v.to_le_bytes());
        }
        let out = to_rgba(f, 2, 2, &data, Rect { x: 1, y: 1, w: 1, h: 1 }, &ColorSpace::default_for(f));
        assert_eq!(out, [255, 255, 255, 128]);
    }

    #[test]
    fn rgb_orders_and_p3() {
        let f = Format::by_name("BGRX").expect("BGRX");
        let mut out = to_rgba(f, 1, 1, &[30, 20, 10, 7], Rect { x: 0, y: 0, w: 1, h: 1 }, &ColorSpace::default_for(f));
        assert_eq!(out, [10, 20, 30, 255], "sin alfa: opaco");
        order_channels(&mut out, f);
        assert_eq!(out, [30, 20, 10, 255]);
        let mut red = [255, 0, 0, 255, 255, 255, 255, 255];
        srgb_to_p3(&mut red);
        assert_eq!(red, [234, 51, 35, 255, 255, 255, 255, 255]);
    }
}

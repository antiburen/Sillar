//! De los planos de un fotograma VP8 a RGBA, con el mismo filtro de color que libwebp.

#[inline]
fn mult_hi(v: i32, c: i32) -> i32 {
    (v * c) >> 8
}
#[inline]
fn clip8(v: i32) -> u8 {
    if v & !16383 == 0 {
        (v >> 6) as u8
    } else if v < 0 {
        0
    } else {
        255
    }
}
#[inline]
fn yuv(y: i32, u: i32, v: i32, o: &mut [u8]) {
    let yy = mult_hi(y, 19077);
    o[0] = clip8(yy + mult_hi(v, 26149) - 14234);
    o[1] = clip8(yy - mult_hi(u, 6419) - mult_hi(v, 13320) + 8708);
    o[2] = clip8(yy + mult_hi(u, 33050) - 17685);
    o[3] = 255;
}

#[allow(clippy::too_many_arguments)]
fn upsample_pair(top_y: &[u8], bot_y: Option<&[u8]>, tu: &[u8], tv: &[u8], cu: &[u8], cv: &[u8], top: &mut [u8], bot: Option<&mut [u8]>, len: usize) {
    let load = |u: u8, v: u8| -> u32 { u as u32 | (v as u32) << 16 };
    let last = (len - 1) >> 1;
    let mut tl = load(tu[0], tv[0]);
    let mut l = load(cu[0], cv[0]);
    let mut bot = bot;
    let uv0 = (3 * tl + l + 0x0002_0002) >> 2;
    yuv(top_y[0] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, &mut top[0..4]);
    if let (Some(by), Some(b)) = (bot_y, bot.as_mut()) {
        let uv0 = (3 * l + tl + 0x0002_0002) >> 2;
        yuv(by[0] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, &mut b[0..4]);
    }
    for x in 1..=last {
        let t = load(tu[x], tv[x]);
        let uv = load(cu[x], cv[x]);
        let avg = tl + t + l + uv + 0x0008_0008;
        let d12 = (avg + 2 * (t + l)) >> 3;
        let d03 = (avg + 2 * (tl + uv)) >> 3;
        let uv0 = (d12 + tl) >> 1;
        let uv1 = (d03 + t) >> 1;
        yuv(top_y[2 * x - 1] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, &mut top[(2 * x - 1) * 4..(2 * x - 1) * 4 + 4]);
        yuv(top_y[2 * x] as i32, (uv1 & 0xff) as i32, (uv1 >> 16) as i32, &mut top[2 * x * 4..2 * x * 4 + 4]);
        if let (Some(by), Some(b)) = (bot_y, bot.as_mut()) {
            let uv0 = (d03 + l) >> 1;
            let uv1 = (d12 + uv) >> 1;
            yuv(by[2 * x - 1] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, &mut b[(2 * x - 1) * 4..(2 * x - 1) * 4 + 4]);
            yuv(by[2 * x] as i32, (uv1 & 0xff) as i32, (uv1 >> 16) as i32, &mut b[2 * x * 4..2 * x * 4 + 4]);
        }
        tl = t;
        l = uv;
    }
    if len & 1 == 0 {
        let uv0 = (3 * tl + l + 0x0002_0002) >> 2;
        yuv(top_y[len - 1] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, &mut top[(len - 1) * 4..len * 4]);
        if let (Some(by), Some(b)) = (bot_y, bot.as_mut()) {
            let uv0 = (3 * l + tl + 0x0002_0002) >> 2;
            yuv(by[len - 1] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, &mut b[(len - 1) * 4..len * 4]);
        }
    }
}

pub(crate) fn to_rgba(yp: &[u8], up: &[u8], vp: &[u8], ys: usize, cs: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    let yrow = |r: usize| &yp[r * ys..r * ys + w];
    let cw = w.div_ceil(2);
    let urow = |r: usize| &up[r * cs..r * cs + cw];
    let vrow = |r: usize| &vp[r * cs..r * cs + cw];
    // Fila 0 sola.
    {
        let (first, _) = out.split_at_mut(w * 4);
        upsample_pair(yrow(0), None, urow(0), vrow(0), urow(0), vrow(0), first, None, w);
    }
    let mut r = 1;
    while r + 1 < h {
        let k = r / 2;
        let (a, b) = out[r * w * 4..(r + 2) * w * 4].split_at_mut(w * 4);
        upsample_pair(yrow(r), Some(yrow(r + 1)), urow(k), vrow(k), urow(k + 1), vrow(k + 1), a, Some(b), w);
        r += 2;
    }
    if h % 2 == 0 && h > 1 {
        let k = h / 2 - 1;
        let o = &mut out[(h - 1) * w * 4..h * w * 4];
        upsample_pair(yrow(h - 1), None, urow(k), vrow(k), urow(k), vrow(k), o, None, w);
    }
    out
}

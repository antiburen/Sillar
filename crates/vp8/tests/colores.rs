//! Los fotogramas del codificador de las pruebas se decodifican con el color que dicen.

#![forbid(unsafe_code)]

use sillar_vp8::by_hand::{key_frame, repeat_frame};
use sillar_vp8::{Decoder, Picture};

/// Todos los pixeles de la imagen (sin el borde) son `yuv`.
fn assert_color(p: &Picture, width: usize, height: usize, yuv: [u8; 3]) {
    assert_eq!((p.width, p.height), (width, height));
    let planes = [
        (p.y(), p.y_stride(), width, height),
        (p.u(), p.uv_stride(), width.div_ceil(2), height.div_ceil(2)),
        (p.v(), p.uv_stride(), width.div_ceil(2), height.div_ceil(2)),
    ];
    for (plane, (data, stride, w, h)) in planes.into_iter().enumerate() {
        for row in 0..h {
            assert!(
                data[row * stride..][..w].iter().all(|&b| b == yuv[plane]),
                "plano {plane}, fila {row}: {:?} en vez de {}",
                &data[row * stride..][..w],
                yuv[plane]
            );
        }
    }
}

#[test]
fn flat_frames_decode_to_their_color_and_stay() {
    let mut d = Decoder::new(1 << 20);
    // Los extremos de cada clase de coeficiente y los colores que usan las pruebas del navegador.
    let colors = [[128, 128, 128], [81, 90, 240], [41, 240, 110], [235, 128, 128], [16, 0, 255], [129, 127, 130], [132, 124, 140], [110, 160, 100]];
    for (i, yuv) in colors.into_iter().enumerate() {
        let (w, h) = [(64, 48), (80, 60), (16, 16), (1, 1), (33, 17)][i % 5];
        let key = d.decode(&key_frame(w, h, yuv)).unwrap().unwrap();
        assert_color(&key, w.into(), h.into(), yuv);
        for _ in 0..3 {
            let same = d.decode(&repeat_frame(w, h)).unwrap().unwrap();
            assert_color(&same, w.into(), h.into(), yuv);
        }
    }
}

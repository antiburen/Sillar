//! El cuerpo de una respuesta mientras llega, en bloques.
//!
//! En un solo `Vec`, un cuerpo de 20 MB se copiaba entero varias veces segun crecia y otra al
//! entregarlo. En bloques cada byte se copia al llegar y una vez mas al juntarlo en lo que pide la
//! pagina, del tamano justo. Lo que se reserva sale de los bytes recibidos, nunca del tamano que
//! declare el servidor.

use std::sync::Arc;

/// Tamano de cada bloque salvo el ultimo.
pub(crate) const BLOCK: usize = 256 << 10;

/// Bytes guardados: todos los bloques menos el ultimo estan llenos.
pub(crate) fn len(blocks: &[Vec<u8>]) -> usize {
    blocks.last().map_or(0, |last| (blocks.len() - 1) * BLOCK + last.len())
}

pub(crate) fn push(blocks: &mut Vec<Vec<u8>>, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        match blocks.last_mut().filter(|b| b.len() < BLOCK) {
            Some(last) => {
                let n = (BLOCK - last.len()).min(bytes.len());
                if last.capacity() - last.len() < n {
                    last.reserve_exact(BLOCK - last.len());
                }
                last.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
            }
            None => {
                // El primero, a la medida: casi todos los cuerpos son pequenos.
                let n = bytes.len().min(BLOCK);
                let mut block = Vec::with_capacity(if blocks.is_empty() { n } else { BLOCK });
                block.extend_from_slice(&bytes[..n]);
                blocks.push(block);
                bytes = &bytes[n..];
            }
        }
    }
}

/// Todo seguido, sin capacidad de sobra: un `ArrayBuffer` que se quede con ello no guarda de mas.
pub(crate) fn join(mut blocks: Vec<Vec<u8>>) -> Vec<u8> {
    if blocks.len() <= 1 {
        let mut one = blocks.pop().unwrap_or_default();
        one.shrink_to_fit();
        return one;
    }
    let mut all = Vec::with_capacity(len(&blocks));
    for block in blocks {
        all.extend_from_slice(&block);
    }
    all
}

/// Todo seguido y compartido, sin pasar por un `Vec` intermedio.
pub(crate) fn share(blocks: Vec<Vec<u8>>) -> Arc<[u8]> {
    if let [one] = blocks.as_slice() {
        return Arc::from(one.as_slice());
    }
    let mut all: Arc<[u8]> = std::iter::repeat_n(0, len(&blocks)).collect();
    if let Some(mut rest) = Arc::get_mut(&mut all) {
        for block in blocks {
            let (here, after) = rest.split_at_mut(block.len());
            here.copy_from_slice(&block);
            rest = after;
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(pieces: &[usize]) -> (Vec<Vec<u8>>, Vec<u8>) {
        let (mut blocks, mut plain) = (Vec::new(), Vec::new());
        for &n in pieces {
            let piece: Vec<u8> = (plain.len()..plain.len() + n).map(|i| (i % 251) as u8).collect();
            push(&mut blocks, &piece);
            plain.extend_from_slice(&piece);
        }
        (blocks, plain)
    }

    #[test]
    fn pieces_of_any_size_come_out_as_they_went_in() {
        let cases: [&[usize]; 7] = [&[], &[0], &[10], &[10, 20, 0, 30], &[BLOCK], &[BLOCK - 1, 2, 3 * BLOCK + 5, 1], &[100, BLOCK, BLOCK, 7]];
        for pieces in cases {
            let (blocks, plain) = filled(pieces);
            assert_eq!(len(&blocks), plain.len(), "{pieces:?}");
            assert!(blocks.iter().rev().skip(1).all(|b| b.len() == BLOCK), "{pieces:?}");
            assert_eq!(&*share(blocks.clone()), &plain[..], "{pieces:?}");
            let joined = join(blocks);
            assert_eq!(joined, plain, "{pieces:?}");
            assert_eq!(joined.capacity(), plain.len(), "{pieces:?}");
        }
    }

    #[test]
    fn what_is_kept_is_bounded_by_what_arrived() {
        let (small, _) = filled(&[1024]);
        assert_eq!(small.iter().map(Vec::capacity).sum::<usize>(), 1024);
        let (large, plain) = filled(&[1000; 3000]);
        assert!(large.iter().map(Vec::capacity).sum::<usize>() < plain.len() + BLOCK);
    }
}

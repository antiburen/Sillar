//! Topes de lo que una pagina hostil puede hacer crecer.

/// Animadores de un documento que se atienden.
pub const MAX_ANIMATORS: usize = 4096;
/// Entradas de `begin` o de `end` de un animador, y finales que se recuerdan.
pub const MAX_INSTANCES: usize = 256;
/// Valores de `values`, `keyTimes` o `keySplines`.
pub const MAX_VALUES: usize = 4096;
/// Bytes de un atributo de animacion.
pub const MAX_VALUE_LEN: usize = 1 << 16;
/// Numeros que se mezclan dentro de un valor.
pub const MAX_NUMBERS: usize = 1 << 14;
/// Segundos: ningun instante pasa de aqui.
pub const MAX_SECONDS: f64 = 1e9;
/// Entradas de `begin` y `end` de todo el documento: lo que pasa de aqui no cuenta.
pub const MAX_TRIGGERS: usize = 1 << 16;
/// Trabajo de sincronia de una vez (sucesos atendidos y pedidos); pasado, se para. Un salto largo
/// tiene `STEPS_PER_SECOND` mas por cada segundo saltado, hasta `MAX_JUMP`.
pub const MAX_STEPS: usize = 100_000;
pub const STEPS_PER_SECOND: usize = 1000;
pub const MAX_JUMP: usize = 1_000_000;
/// Sucesos en espera; pasados, la sincronia se para.
pub const MAX_QUEUE: usize = 1 << 17;
/// Bytes de `values`, `from`, `to` y `by` de todo el documento.
pub const MAX_VALUE_BYTES: usize = 1 << 22;
/// Longitud de una lista de transformaciones sumadas.
pub const MAX_TRANSFORM: usize = 1 << 13;
/// Bytes que se leen en una muestra para sumar valores unos sobre otros.
pub const MAX_SAMPLE_BYTES: usize = 1 << 20;

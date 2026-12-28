//! Limites frente a entradas hostiles. Superarlos degrada el resultado, nunca aborta.

/// Profundidad maxima del arbol de cajas. Las cajas mas profundas se colocan como hermanas de
/// la ultima admitida. Acota la recursion del layout y con ella la pila que consume: menos de
/// 700 KiB en el peor caso medido, asi que basta un hilo con 1 MiB.
pub const MAX_BOX_DEPTH: u32 = 150;
/// Raices aparte (`<foreignObject>`) que se colocan en un documento; las demas no tienen caja.
pub const MAX_ISLANDS: usize = 4096;
/// Raices aparte anidadas unas dentro de otras; las de mas adentro no tienen caja.
pub const MAX_ISLAND_DEPTH: usize = 4;
/// Colocaciones que admite una pasada, ademas de 64 por caja. A partir de ahi cada caja se queda
/// con una medida que ya tenga, aunque fuera con otro alto. Solo lo alcanzan muchas cajas con
/// `overflow: auto` y altos porcentuales anidadas.
pub const LAYOUT_BUDGET: usize = 20_000;
/// Cambios de eje de escritura anidados que se giran. Cada uno vuelve a copiar todo lo que lleva
/// dentro; los de mas adentro siguen en el eje de su contenedor.
pub const MAX_AXIS_CHANGES: u8 = 8;
/// Pistas maximas de una rejilla en cada eje.
pub const MAX_GRID_TRACKS: usize = 10_000;
/// Ultima linea de la rejilla implicita: lo que la colocacion automatica lleve mas alla queda en
/// la ultima pista (CSS Grid permite recortar). Sin esto, cada elemento puede anadir mil pistas.
pub(crate) const MAX_GRID_END: i32 = 1 << 18;
/// Pistas que suman los elementos de varias que cuentan para el tamano de un eje, de los que
/// abarcan menos a los que mas; los demas se colocan pero no hacen crecer ninguna.
pub(crate) const MAX_SPANNED_TRACKS: usize = 1 << 20;
/// Columnas maximas de una tabla.
pub const MAX_TABLE_COLUMNS: usize = 10_000;
/// `colspan` maximo, como en HTML.
pub const MAX_COLSPAN: usize = 1000;
/// `rowspan` maximo, como en HTML.
pub const MAX_ROWSPAN: usize = 65_534;
/// Columnas maximas de un contenedor multicolumna.
pub const MAX_COLUMNS: usize = 1000;
/// Tramos del contorno de un `shape-outside` (tambien puntos de su `polygon()`). Una forma que
/// pide mas se ignora: el flotado se rodea por su caja de margen.
pub const MAX_SHAPE_EDGES: usize = 16_384;
/// Lado maximo, en pixeles, del alfa del que sale la forma de una imagen.
pub const MAX_SHAPE_IMAGE_SIDE: u32 = 2048;
/// Tramos vivos de todas las formas de la pagina (cada flotado guarda los suyos): pasados, las
/// formas nuevas se ignoran.
pub const MAX_SHAPE_LIVE_EDGES: usize = 1 << 20;
/// Tramos que miran las lineas en una pasada: pasados, las formas cuentan por su caja de margen.
pub const MAX_SHAPE_VISITS: usize = 1 << 28;
/// Pixeles de alfa que se piden en una pasada para formas de imagenes y degradados.
pub const MAX_SHAPE_MASK_PIXELS: usize = 1 << 26;
/// Bytes maximos de texto generado por un elemento de `content`.
pub const MAX_GENERATED: usize = 1 << 16;
/// Longitud maxima de los tramos que se envian a dar forma de una vez.
pub(crate) const MAX_RUN_BYTES: usize = 32 << 10;
/// Resultados de medida guardados por caja y tipo de restriccion.
pub(crate) const CACHE_ENTRIES: usize = 3;

/// Cajas colocadas de mas al probar alternativas de `position-try-fallbacks` en una pasada: un
/// fijo y tantas por caja del arbol. Sin mas, se quedan las elegidas antes.
pub(crate) const MAX_TRY_WORK: usize = 4096;
pub(crate) const TRY_WORK_PER_BOX: usize = 8;

/// Comprobaciones de candidatas a ancla (y de sus antepasados) que se hacen como mucho en una
/// pasada. Pasadas estas, las cajas que quedan no encuentran ancla.
pub const MAX_ANCHOR_STEPS: usize = 1 << 22;

/// Casillas de una rejilla que se miran para cortar sus rayas, y trozos de raya por caja.
pub const MAX_GAP_CELLS: usize = 1 << 18;
pub const MAX_GAP_SEGMENTS: usize = 1 << 16;

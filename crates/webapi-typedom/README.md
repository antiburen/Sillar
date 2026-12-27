# sillar-webapi-typedom

CSS Typed OM para scripts: los valores (`CSSStyleValue`, `CSSKeywordValue`, `CSSUnparsedValue`,
`CSSNumericValue`, `CSSUnitValue` y las `CSSMath*`, las transformaciones, `CSSImageValue`,
`CSSPositionValue`), las fabricas `CSS.px()`..., y `StylePropertyMap(ReadOnly)`:
`element.attributeStyleMap`, `element.computedStyleMap()` y `CSSStyleRule.styleMap`. Las clases estan en
`typedom.js`, que no corre hasta que la pagina usa algo suyo; aqui van los nombres y las pocas
primitivas que necesitan (analizar un valor con el analizador del motor, el estilo computado). Los mapas
leen y escriben a traves de los `CSSStyleDeclaration` del CSSOM, asi que lo que se escribe es lo que se
pinta. En un worker estan solo las clases que Chrome le da, sin `CSS`
ni los miembros de elementos.

## Dependencias permitidas
`sillar-css`, `sillar-css-syntax`, `sillar-dom`, `sillar-js`, `sillar-webapi-core`.

## Interfaz publica
Ninguna para integradores: lo marcado `#[doc(hidden)]` es interno de sillar-webapi.

## Invariantes de seguridad
- El guion toma lo que usa antes de que la pagina pueda cambiarlo y el estado de cada objeto va en un
  `WeakMap` que no ve.
- Los textos que se analizan tienen tope de longitud, profundidad y piezas (`MAX_*`), y escribir, comparar o
  sumar un valor, de trabajo (`MAX_WORK`): los operandos compartidos lo harian exponencial.
- Lo que las primitivas crean a medias va enraizado: `Runtime::array` no sujeta lo que devuelve.

## Pruebas
`cargo test -p sillar-engine --test typedom`; las trampas de la pagina, en `--test internal`, y la recoleccion
en cada reserva, `cargo test -p sillar-webapi --test typedom`.

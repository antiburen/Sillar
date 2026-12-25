# dom

**Resumen:** Árbol en arena con ids generacionales, recorridos iterativos, árboles de sombra con slots y árbol aplanado, y pruebas.

`getElementById` (del documento, de fragmentos y de raíces de sombra), `element_by_id` y el acceso por nombre de la ventana
(`window.<id>`, y `name` en marcos, `embed`, `form`, `img` y `object`) usan un índice de elementos por `id` y `name` que se
crea la primera vez que se pide y se pone al día con los cambios de atributos y de nodos, sin recorrer el documento. Hasta
1 048 576 entradas; con más, se busca recorriendo.

Vida de los nodos separados: los envoltorios de un árbol viven o mueren juntos (cada uno enlaza con el guardián del árbol,
que tiene el conjunto de todos, y el recolector lo sigue). Una `NodeList` estática y un rango sujetan lo que citan
aunque deje su árbol: la lista, mientras nada se va, solo el árbol; cuando un subárbol sale, pasa a sujetar uno a uno los
nodos suyos que iban dentro, y el rango, el árbol nuevo de sus extremos (`webapi-core/src/holds.rs`).

El texto de los nodos y los atributos se guarda en UTF-8: un surrogate suelto que escriba un script (atributo, nodo de
texto) se convierte en U+FFFD, y en otros navegadores se conserva. Pendiente.

Probado y descartado: un atajo al insertar para elementos sin hijos ni atributos que hagan algo, que saltaba los pasos de
inserción. En crear e insertar no se distingue del ruido y habría que tenerlo al día con cada paso de inserción nuevo.

Coste de cruzar del script al árbol: un argumento de texto ASCII de hasta 46 bytes llega sin reservar memoria
(`ArgStr`); el nombre y el valor de un atributo pasan al script sin copia intermedia; `style`, `classList`, `dataset`,
`attributes`, `childNodes` y `children` se leen de un nombre privado del envoltorio a partir de la segunda vez (el
almacén privado sigue siendo el que vale y el que viaja al adoptar el nodo).

Probado y descartado: no serializar el atributo `style` hasta que alguien lo lea. Se midió el techo, quitando la
serialización entera de las escrituras sin poner nada en su lugar: 8 % menos con una declaración y 25 % con ocho. Hecho de
verdad habría que restarle decidir en cada escritura si el texto volvería a dar el mismo bloque, así que no compensa tocar
el tipo del valor de los atributos.

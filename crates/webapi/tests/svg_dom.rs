//! El DOM de SVG que no necesita geometria: `SVGPoint`, `SVGRect`, `SVGMatrix` y las listas, con
//! lo que Chrome 159 responde. Lo que se pinta se prueba en `sillar-engine`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::WindowOptions;

/// Con un `<svg id=s>` dentro, `mk(nombre, atributos)` y `caught(f)`.
const SETUP: &str = r#"
    const NS = 'http://www.w3.org/2000/svg';
    const mk = (name, attrs = {}) => { const e = document.createElementNS(NS, name); for (const k in attrs) e.setAttribute(k, attrs[k]); return s.appendChild(e); };
    const s = document.body.appendChild(document.createElementNS(NS, 'svg'));
    const caught = f => { try { f(); return 'nada'; } catch (e) { return e.name + ': ' + e.message; } };
    const tag = v => Object.prototype.toString.call(v).slice(8, -1);
"#;

fn svg(body: &str) {
    let (mut w, _) = window_with("<!DOCTYPE html><body></body>", WindowOptions { url: "https://example.test/".into(), ..Default::default() });
    check(&mut w, &format!("{SETUP}{body}"));
}

#[test]
fn puntos_rectangulos_y_matrices_son_los_de_svg() {
    svg(r#"
        const p = s.createSVGPoint(), r = s.createSVGRect(), m = s.createSVGMatrix();
        eq([tag(p), tag(r), tag(m), p instanceof DOMPoint, r instanceof DOMRect, m instanceof DOMMatrix].join(), 'SVGPoint,SVGRect,SVGMatrix,false,false,false');
        eq(Object.getOwnPropertyNames(SVGPoint.prototype).join(), 'x,y,matrixTransform,constructor');
        eq(Object.getOwnPropertyNames(SVGRect.prototype).join(), 'x,y,width,height,constructor');
        eq(Object.getOwnPropertyNames(SVGMatrix.prototype).join(), 'a,b,c,d,e,f,flipX,flipY,inverse,multiply,rotate,rotateFromVector,scale,scaleNonUniform,skewX,skewY,translate,constructor');
        eq(caught(() => new SVGPoint()).split(':')[0], 'TypeError');
        p.x = 0.1; m.a = 0.1; eq([p.x, m.a].join(), '0.10000000149011612,0.1', 'puntos float, matrices double');
        r.width = -5; eq(r.width, -5);
        const t = s.createSVGMatrix().translate(10, 20).scale(2).rotate(90);
        eq([t.a, t.b, t.c, t.d, t.e, t.f].map(v => Math.round(v * 100) / 100 + 0).join(' '), '0 2 -2 0 10 20');
        p.x = 1; p.y = 2;
        const q = p.matrixTransform(s.createSVGMatrix().translate(5, 7));
        eq([tag(q), q.x, q.y].join(), 'SVGPoint,6,9');
        eq(new DOMMatrix().multiply(s.createSVGMatrix().translate(1, 2)).toString(), 'matrix(1, 0, 0, 1, 1, 2)');
        eq(caught(() => p.matrixTransform()), "TypeError: Failed to execute 'matrixTransform' on 'SVGPoint': 1 argument required, but only 0 present.");
        eq(caught(() => p.matrixTransform(new DOMMatrix())), "TypeError: Failed to execute 'matrixTransform' on 'SVGPoint': parameter 1 is not of type 'SVGMatrix'.");
        eq(caught(() => s.createSVGMatrix().scale(0).inverse()), "InvalidStateError: Failed to execute 'inverse' on 'SVGMatrix': The matrix is not invertible.");
        eq(caught(() => s.createSVGMatrix().rotateFromVector(0, 1)), "InvalidAccessError: Failed to execute 'rotateFromVector' on 'SVGMatrix': Arguments cannot be zero.");
        eq(caught(() => s.createSVGMatrix().translate(1)), "TypeError: Failed to execute 'translate' on 'SVGMatrix': 2 arguments required, but only 1 present.");
        eq(caught(() => { s.createSVGMatrix().a = NaN; }), "TypeError: Failed to set the 'a' property on 'SVGMatrix': The provided double value is non-finite.");
        eq(caught(() => { p.x = NaN; }), "TypeError: Failed to set the 'x' property on 'SVGPoint': The provided float value is non-finite.");
    "#);
}

#[test]
fn los_puntos_de_un_poligono_estan_vivos() {
    svg(r#"
        const po = mk('polygon', { points: '0 0 10 0,10 10' }), l = po.points;
        eq([tag(l), tag(l[0]), l === po.points, l === po.animatedPoints, l.getItem(0) === l[0]].join(), 'SVGPointList,SVGPoint,true,false,true');
        eq([l.length, l.numberOfItems, Object.keys(l).join(''), 2 in l, 3 in l, l[3]].join(), '3,3,012,true,false,');
        l[1].x = 20; eq(po.getAttribute('points'), '0 0 20 0 10 10');
        const p = s.createSVGPoint(); p.x = 3; p.y = 4.5;
        eq(l.appendItem(p), p); eq(po.getAttribute('points'), '0 0 20 0 10 10 3 4.5');
        p.y = 5; eq(po.getAttribute('points'), '0 0 20 0 10 10 3 5', 'el que entra sigue siendo el mismo');
        const q = l.appendItem(l[0]); assert(q !== l[0], 'lo que ya esta en la lista entra como copia');
        const other = mk('polygon'); assert(other.points.appendItem(l[0]) !== l[0]); eq(other.getAttribute('points'), '0 0');
        l[0] = s.createSVGPoint(); eq(po.getAttribute('points'), '0 0 20 0 10 10 3 5 0 0');
        const first = l[0];
        po.setAttribute('points', '7 8 9 10');
        eq([l.length, l[0].x, l[0] === first].join(), '2,7,false');
        first.x = 100; eq(po.getAttribute('points'), '7 8 9 10', 'lo que salio de la lista ya no escribe');
        const gone = l.removeItem(0); gone.x = 50; eq(po.getAttribute('points'), '9 10');
        l.clear(); eq(po.getAttribute('points'), null);
        for (const [text, len] of [['1 2 3', 1], ['1 2 3 4 x', 0], ['1,2,,3,4', 0], ['1 2,3 4,', 2], [' 1-2 3-4', 2], ['1e2 .5', 1]]) eq(mk('polyline', { points: text }).points.length, len, text);
        const two = mk('polyline', { points: '1 2' }).points;
        eq(caught(() => two.getItem(10)), "IndexSizeError: Failed to execute 'getItem' on 'SVGPointList': The index provided (10) is greater than the maximum bound (1).");
        eq(caught(() => two.removeItem(1)), "IndexSizeError: Failed to execute 'removeItem' on 'SVGPointList': The index provided (1) is greater than or equal to the maximum bound (1).");
        eq(caught(() => { two[1] = s.createSVGPoint(); }), "IndexSizeError: Failed to set an indexed property [1] on 'SVGPointList': The index provided (1) is greater than or equal to the maximum bound (1).");
        eq(caught(() => two.appendItem(new DOMPoint())), "TypeError: Failed to execute 'appendItem' on 'SVGPointList': parameter 1 is not of type 'SVGPoint'.");
        const fixed = po.animatedPoints; po.setAttribute('points', '1 1');
        eq(caught(() => { fixed[0].x = 9; }), "NoModificationAllowedError: Failed to set the 'x' property on 'SVGPoint': This object is read-only.");
        eq(caught(() => fixed.clear()).split(':')[0], 'NoModificationAllowedError');
    "#);
}

#[test]
fn las_demas_listas_copian_y_se_vacian_con_un_valor_malo() {
    svg(r#"
        const a = mk('text', { rotate: '1' }), b = mk('text');
        const item = a.rotate.baseVal.getItem(0), copy = b.rotate.baseVal.appendItem(item);
        item.value = 9;
        eq([a.getAttribute('rotate'), b.getAttribute('rotate'), copy === item].join(), '9,1,false');
        const l = a.rotate.baseVal; l.appendItem(l[0]); eq(a.getAttribute('rotate'), '9 9');
        const g = mk('g', { transform: 'translate(1)' }), h = mk('g');
        h.transform.baseVal.appendItem(g.transform.baseVal.getItem(0));
        eq([g.getAttribute('transform'), h.getAttribute('transform')].join(), 'translate(1),translate(1)');
        for (const [name, attrs, read] of [['text', { rotate: '1 2 x 4' }, 'rotate'], ['text', { rotate: '1,,2' }, 'rotate'], ['text', { x: '1 2 x 4' }, 'x'], ['g', { transform: 'translate(1) bogus(2)' }, 'transform']])
            eq(mk(name, attrs)[read].baseVal.length, 0, JSON.stringify(attrs));
    "#);
}

#[test]
fn la_matriz_de_una_transformacion_y_view_box_estan_vivos() {
    svg(r#"
        const g = mk('g', { transform: 'translate(1 2)' }), t = g.transform.baseVal[0], m = t.matrix;
        eq([tag(m), m.e, m.f, t.matrix === m].join(), 'SVGMatrix,1,2,true');
        m.e = 50; eq(g.getAttribute('transform'), 'matrix(1 0 0 1 50 2)'); eq(t.type, SVGTransform.SVG_TRANSFORM_MATRIX);
        t.setScale(2, 3); eq([m.a, m.d, m.e].join(), '2,3,0');
        eq(caught(() => { g.transform.animVal[0].matrix.a = 1; }).split(':')[0], 'NoModificationAllowedError');
        const moved = s.createSVGTransformFromMatrix(s.createSVGMatrix().translate(3, 4)); eq([moved.type, moved.matrix.e].join(), '1,3');
        // `DOMMatrix2DInit`: cualquier diccionario, con la identidad en lo que falte.
        eq(s.createSVGTransformFromMatrix(new DOMMatrix([1, 0, 0, 1, 5, 6])).matrix.f, 6);
        eq(s.createSVGTransformFromMatrix({ m41: 7 }).matrix.e, 7);
        const plain = s.createSVGTransformFromMatrix(); eq([plain.matrix.a, plain.matrix.e].join(), '1,0');
        moved.setMatrix(); eq([moved.matrix.d, moved.matrix.e].join(), '1,0');
        moved.setMatrix({ a: 2, m11: 2, f: 3 }); eq([moved.matrix.a, moved.matrix.f].join(), '2,3');
        eq(caught(() => moved.setMatrix({ a: 2, m11: 3 })), "TypeError: Failed to execute 'setMatrix' on 'SVGTransform': The dictionary members of a matrix do not match.");
        eq(caught(() => moved.setMatrix(1)), "TypeError: Failed to execute 'setMatrix' on 'SVGTransform': parameter 1 is not of type 'DOMMatrix2DInit'.");
        s.setAttribute('viewBox', '1 2 3 4');
        const vb = s.viewBox.baseVal;
        eq([tag(vb), vb.x, vb.height, vb === s.viewBox.baseVal].join(), 'SVGRect,1,4,true');
        vb.width = 30; eq(s.getAttribute('viewBox'), '1 2 30 4');
        s.setAttribute('viewBox', '0 0 8 9'); eq(vb.width, 8);
        eq(caught(() => { s.viewBox.animVal.x = 1; }).split(':')[0], 'NoModificationAllowedError');
    "#);
}

/// Las clases se crean al primer uso: lo que la pagina haya cambiado antes no les llega.
#[test]
fn las_clases_de_svg_no_pasan_por_lo_de_la_pagina() {
    svg(r#"
        const po = mk('polygon', { points: '1 2 3 4' });
        let seen = 0;
        const hit = () => { seen++; };
        const trap = (o, k, d) => Object.defineProperty(o, k, Object.assign(Object.create(null), d, { configurable: true }));
        trap(Object.prototype, 'get', { get: hit });
        trap(Object.prototype, 'value', { get: hit });
        trap(Array.prototype, '0', { set: hit });
        WeakMap.prototype.get = hit; WeakMap.prototype.set = hit; Array.prototype.forEach = hit; Array.prototype[Symbol.iterator] = hit;
        const x = po.points[1].x, e = s.createSVGMatrix().translate(5, 6).e, y = s.createSVGPoint().y, w = s.createSVGRect().width;
        po.points[0].x = 8;
        delete Object.prototype.get; delete Object.prototype.value; delete Array.prototype['0'];
        eq([x, e, y, w, po.getAttribute('points'), seen].join(), '3,5,0,0,8 2 3 4,0');
    "#);
}

#[test]
fn las_primitivas_que_se_pintan_reflejan_sus_atributos() {
    svg(r#"
        const f = mk('filter'), add = (tag, a) => { const e = mk(tag, a); f.appendChild(e); return e; };
        const made = ['feBlend', 'feColorMatrix', 'feComponentTransfer', 'feComposite', 'feDropShadow', 'feFlood', 'feGaussianBlur', 'feMerge', 'feMergeNode', 'feMorphology', 'feOffset', 'feFuncR', 'feFuncA']
            .map(t => tag(add(t)));
        eq(made.join(), 'SVGFEBlendElement,SVGFEColorMatrixElement,SVGFEComponentTransferElement,SVGFECompositeElement,SVGFEDropShadowElement,SVGFEFloodElement,SVGFEGaussianBlurElement,SVGFEMergeElement,SVGFEMergeNodeElement,SVGFEMorphologyElement,SVGFEOffsetElement,SVGFEFuncRElement,SVGFEFuncAElement');
        assert(mk('feFuncG') instanceof SVGComponentTransferFunctionElement);
        const d = add('feDiffuseLighting', {}), sp = add('feSpecularLighting', { kernelUnitLength: '2 3' });
        const dl = mk('feDistantLight'), pl = mk('fePointLight'), sl = mk('feSpotLight');
        eq([tag(d), tag(sp), tag(dl), tag(pl), tag(sl)].join(),
            'SVGFEDiffuseLightingElement,SVGFESpecularLightingElement,SVGFEDistantLightElement,SVGFEPointLightElement,SVGFESpotLightElement');
        eq([d.surfaceScale.baseVal, d.diffuseConstant.baseVal, sp.specularExponent.baseVal, sp.specularConstant.baseVal, sp.kernelUnitLengthY.baseVal,
            dl.azimuth.baseVal, pl.z.baseVal, sl.limitingConeAngle.baseVal, sl.pointsAtZ.baseVal].join(), '1,1,1,1,3,0,0,0,0');
        dl.elevation.baseVal = 30; sl.specularExponent.baseVal = 4;
        eq([dl.getAttribute('elevation'), sl.getAttribute('specularExponent')].join(), '30,4');
        d.remove(); sp.remove();
        const k = add('feConvolveMatrix', { order: '5 2', kernelMatrix: '1 2 3', targetY: '-1' });
        eq([tag(k), k.orderX.baseVal, k.orderY.animVal, k.targetX.baseVal, k.targetY.baseVal, k.divisor.baseVal, k.bias.baseVal, k.edgeMode.baseVal,
            k.preserveAlpha.baseVal, k.kernelMatrix.baseVal.length, k.kernelUnitLengthX.baseVal].join(), 'SVGFEConvolveMatrixElement,5,2,0,-1,1,0,1,false,3,0');
        k.orderX.baseVal = 7.9; k.targetY.baseVal = 1.9; k.preserveAlpha.baseVal = 1; k.edgeMode.baseVal = SVGFEConvolveMatrixElement.SVG_EDGEMODE_NONE;
        eq(['order', 'targetY', 'preserveAlpha', 'edgeMode'].map(a => k.getAttribute(a)).join(), '7 2,1,true,none');
        assert(k.preserveAlpha instanceof SVGAnimatedBoolean && k.orderX === k.orderX);
        k.remove();
        const noise = add('feTurbulence', { baseFrequency: '1 2', numOctaves: '3.5', seed: '2.5' });
        eq([tag(noise), noise.baseFrequencyX.baseVal, noise.baseFrequencyY.animVal, noise.numOctaves.baseVal, noise.seed.baseVal, noise.type.baseVal, noise.stitchTiles.baseVal].join(),
            'SVGFETurbulenceElement,1,2,1,2.5,2,2');
        noise.baseFrequencyY.baseVal = 5; noise.numOctaves.baseVal = 4.7; noise.type.baseVal = SVGFETurbulenceElement.SVG_TURBULENCE_TYPE_FRACTALNOISE;
        noise.stitchTiles.baseVal = noise.SVG_STITCHTYPE_STITCH;
        eq(['baseFrequency', 'numOctaves', 'type', 'stitchTiles'].map(a => noise.getAttribute(a)).join(), '1 5,4,fractalNoise,stitch');
        assert(noise.numOctaves instanceof SVGAnimatedInteger && noise.numOctaves === noise.numOctaves);
        const move = add('feDisplacementMap', { in2: 'n', xChannelSelector: 'r' });
        eq([tag(move), move.in2.baseVal, move.scale.baseVal, move.xChannelSelector.baseVal, move.yChannelSelector.baseVal, SVGFEDisplacementMapElement.SVG_CHANNEL_B].join(),
            'SVGFEDisplacementMapElement,n,0,4,4,3');
        move.xChannelSelector.baseVal = 1; eq(move.getAttribute('xChannelSelector'), 'R');
        noise.remove(); move.remove();
        const tile = add('feTile', { in: 'b' }), image = add('feImage', { preserveAspectRatio: 'none', width: '30' });
        eq([tag(tile), tag(image), tile.in1.baseVal, image.width.baseVal.value, image.preserveAspectRatio.baseVal.align].join(), 'SVGFETileElement,SVGFEImageElement,b,30,1');
        assert(!('crossOrigin' in image), 'como en Chrome, feImage no tiene crossOrigin');
        image.href.baseVal = '#x'; eq(image.getAttribute('href'), '#x');
        image.preserveAspectRatio.baseVal.align = 2; eq(image.getAttribute('preserveAspectRatio'), 'xMinYMin meet');
        tile.remove(); image.remove();
        const drop = add('feDropShadow'), blur = add('feGaussianBlur', { stdDeviation: '3 4', in: 'SourceAlpha', result: 'b' });
        eq([drop.dx.baseVal, drop.dy.baseVal, drop.stdDeviationX.baseVal, drop.stdDeviationY.baseVal].join(), '2,2,2,2');
        eq([blur.in1.baseVal, blur.result.animVal, blur.stdDeviationX.baseVal, blur.stdDeviationY.animVal].join(), 'SourceAlpha,b,3,4');
        eq([blur.x.baseVal.valueAsString, blur.width.baseVal.valueAsString, f.x.baseVal.valueAsString].join(), '0%,100%,-10%');
        blur.stdDeviationX.baseVal = 7; eq(blur.getAttribute('stdDeviation'), '7 4');
        blur.setStdDeviation(1.5, 2); eq(blur.getAttribute('stdDeviation'), '1.5 2');
        eq(caught(() => blur.setStdDeviation(1)), "TypeError: Failed to execute 'setStdDeviation' on 'SVGFEGaussianBlurElement': 2 arguments required, but only 1 present.");
        for (const [text, want] of [['3', '3,3'], ['3,4 5', '0,0'], ['x', '0,0'], [' 3 , 4 ', '3,4']]) {
            const e = add('feGaussianBlur', { stdDeviation: text });
            eq([e.stdDeviationX.baseVal, e.stdDeviationY.baseVal].join(), want, text);
        }
        const c = add('feComposite', { k1: '1.5', k2: 'x', k3: '2e1', k4: '1px', operator: 'xor' });
        eq([c.k1.baseVal, c.k2.baseVal, c.k3.baseVal, c.k4.baseVal, c.operator.baseVal].join(), '1.5,0,20,0,5');
        const b = add('feBlend', { mode: 'bogus' });
        eq([b.mode.baseVal, SVGFEBlendElement.SVG_FEBLEND_MODE_LUMINOSITY, b.SVG_FEBLEND_MODE_MULTIPLY].join(), '1,16,2');
        b.mode.baseVal = 9; eq(b.getAttribute('mode'), 'hard-light');
        eq(caught(() => { b.mode.baseVal = 0; }), "TypeError: Failed to set the 'baseVal' property on 'SVGAnimatedEnumeration': The enumeration value provided is 0, which is not settable.");
        eq(caught(() => { b.mode.baseVal = 17; }), "TypeError: Failed to set the 'baseVal' property on 'SVGAnimatedEnumeration': The enumeration value provided (17) is larger than the largest allowed value (16).");
        const m = add('feColorMatrix', { values: '1 2 3' });
        const n = s.createSVGNumber(); n.value = 9; m.values.baseVal.appendItem(n); eq(m.getAttribute('values'), '1 2 3 9');
        const fn = add('feFuncR', { type: 'table', tableValues: '0 1 0' });
        eq([fn.type.baseVal, fn.tableValues.baseVal.length, fn.slope.baseVal, fn.offset.baseVal].join(), '2,3,1,0');
        f.setAttribute('href', '#q'); eq(f.href.baseVal, '#q');
    "#);
}

#[test]
fn el_giro_de_un_marcador_y_svg_angle() {
    svg(r#"
        const read = a => { const m = mk('marker', a === null ? {} : { orient: a }), v = m.orientAngle.baseVal; return [m.orientType.baseVal, v.unitType, Math.round(v.value * 10) / 10, v.valueAsString].join(); };
        for (const [text, want] of [[null, '2,1,0,0'], ['auto', '1,1,0,0'], ['auto-start-reverse', '3,1,0,0'], ['45', '2,1,45,45'], ['1rad', '2,3,57.3,1rad'], ['90deg', '2,2,90,90deg'], ['bogus', '2,1,0,0']]) eq(read(text), want, String(text));
        const m = mk('marker', { orient: '45' }), angle = m.orientAngle.baseVal;
        m.setOrientToAuto(); eq([m.getAttribute('orient'), m.orientType.baseVal, angle.value].join(), 'auto,1,0');
        angle.value = 30; eq([m.getAttribute('orient'), m.orientType.baseVal].join(), '30,2');
        m.orientType.baseVal = SVGMarkerElement.SVG_MARKER_ORIENT_AUTO; eq(m.getAttribute('orient'), 'auto');
        m.orientType.baseVal = 2; eq(m.getAttribute('orient'), '0');
        eq(caught(() => { m.orientType.baseVal = 4; }), "TypeError: Failed to set the 'baseVal' property on 'SVGAnimatedEnumeration': The enumeration value provided (4) is larger than the largest allowed value (3).");
        const a = s.createSVGAngle(); eq([tag(a), a.unitType, a.value, a.valueAsString].join(), 'SVGAngle,1,0,0');
        a.value = 180; a.convertToSpecifiedUnits(SVGAngle.SVG_ANGLETYPE_RAD); eq(a.valueAsString, '3.14159rad');
        a.newValueSpecifiedUnits(4, 100); eq([a.unitType, a.value, a.valueAsString].join(), '4,90,100grad');
        a.valueAsString = '  30deg  '; eq([a.unitType, a.value].join(), '2,30');
        eq(caught(() => { a.valueAsString = '30DEG'; }), "SyntaxError: Failed to set the 'valueAsString' property on 'SVGAngle': The value provided ('30DEG') is invalid.");
        eq(caught(() => a.newValueSpecifiedUnits(5, 1)), "NotSupportedError: Failed to execute 'newValueSpecifiedUnits' on 'SVGAngle': Cannot set value with unknown or invalid units (5).");
        m.setOrientToAngle(a); a.value = 0; eq(m.getAttribute('orient'), '30deg');
        eq(caught(() => m.setOrientToAngle({})), "TypeError: Failed to execute 'setOrientToAngle' on 'SVGMarkerElement': parameter 1 is not of type 'SVGAngle'.");
        eq(caught(() => { m.orientAngle.animVal.value = 3; }), "NoModificationAllowedError: Failed to set the 'value' property on 'SVGAngle': This object is read-only.");
    "#);
}

#[test]
fn el_texto_sobre_un_trazado_refleja_sus_atributos() {
    svg(r#"
        const t = mk('textPath', { href: '#a', startOffset: '50%' });
        eq(tag(t), 'SVGTextPathElement');
        eq(Object.getOwnPropertyNames(SVGTextPathElement.prototype).filter(k => !k.startsWith('TEXTPATH_') && k !== 'constructor').join(), 'startOffset,method,spacing,side,href');
        eq([t.startOffset.baseVal.unitType, t.startOffset.baseVal.valueAsString, t.method.baseVal, t.spacing.baseVal, t.side.baseVal, t.href.baseVal].join(), '2,50%,1,2,1,#a');
        t.startOffset.baseVal.value = 12; t.method.baseVal = SVGTextPathElement.TEXTPATH_METHODTYPE_STRETCH; t.spacing.baseVal = 1; t.side.baseVal = 2;
        eq(['method', 'spacing', 'side'].map(a => t.getAttribute(a)).join(), 'stretch,auto,right');
        eq(SVGTextPathElement.TEXTPATH_SIDETYPE_RIGHT, 2);
        assert(t instanceof SVGTextContentElement && !(t instanceof SVGTextPositioningElement));
    "#);
}

#[test]
fn las_listas_de_palabras_reflejan_sus_atributos() {
    svg(r#"
        const r = mk('rect', { requiredExtensions: '  a \n b ', systemLanguage: ' a , ,b,' });
        const e = r.requiredExtensions, l = r.systemLanguage;
        eq([tag(l), l === r.systemLanguage, [...e].join('|'), [...l].join('|'), e.length, l.numberOfItems, l[2], Object.keys(e).join()].join(), 'SVGStringList,true,a|b,a||b|,2,4,b,0,1');
        eq(e.appendItem(5), '5'); eq(r.getAttribute('requiredExtensions'), 'a b 5');
        l.initialize('en'); l.appendItem('fr'); l.insertItemBefore('de', 0); eq(r.getAttribute('systemLanguage'), 'de,en,fr');
        l[1] = 'es'; eq([l.removeItem(0), l.replaceItem('it', 1), r.getAttribute('systemLanguage')].join(), 'de,it,es,it');
        l.clear(); eq([r.getAttribute('systemLanguage'), l.length].join(), ',0');
        eq(caught(() => l.getItem(0)), "IndexSizeError: Failed to execute 'getItem' on 'SVGStringList': The index provided (0) is greater than or equal to the maximum bound (0).");
        eq(caught(() => { l[3] = 'x'; }), "IndexSizeError: Failed to set an indexed property [3] on 'SVGStringList': The index provided (3) is greater than the maximum bound (0).");
        eq(caught(() => l.getItem()), "TypeError: Failed to execute 'getItem' on 'SVGStringList': 1 argument required, but only 0 present.");
        assert(mk('mask').systemLanguage instanceof SVGStringList && mk('animate').requiredExtensions instanceof SVGStringList);
    "#);
}

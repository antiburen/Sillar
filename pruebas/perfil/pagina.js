// Carga de entrenamiento: programas corrientes de pagina, distintos de los del banco.
const rnd=(s=>()=>(s=(s*1103515245+12345)&0x7fffffff)/0x7fffffff)(42);
class Emisor{#l=new Map;on(t,f){let a=this.#l.get(t);if(!a)this.#l.set(t,a=[]);a.push(f);return()=>a.splice(a.indexOf(f),1)}emit(t,...x){for(const f of this.#l.get(t)??[])f(...x)}}
function lexico(src){const out=[];let i=0;while(i<src.length){const c=src.charCodeAt(i);if(c<=32){i++;continue}if(c>=48&&c<=57){let j=i;while(j<src.length&&src.charCodeAt(j)>=48&&src.charCodeAt(j)<=57)j++;out.push({tipo:'num',valor:+src.slice(i,j),pos:i});i=j;continue}if(/[a-z_]/i.test(src[i])){let j=i;while(j<src.length&&/\w/.test(src[j]))j++;out.push({tipo:'id',valor:src.slice(i,j),pos:i});i=j;continue}out.push({tipo:src[i],valor:src[i],pos:i});i++}return out}
class Parser{constructor(t){this.t=t;this.i=0}get p(){return this.t[this.i]}come(x){if(this.p&&this.p.tipo===x)return this.t[this.i++];throw new SyntaxError('esperaba '+x)}
expr(n=0){let a=this.atomo();const P={'+':1,'-':1,'*':2,'/':2};while(this.p&&P[this.p.tipo]>n){const o=this.t[this.i++].tipo;a={op:o,a,b:this.expr(P[o])}}return a}
atomo(){const t=this.p;if(!t)throw new SyntaxError('fin');if(t.tipo==='num'){this.i++;return{op:'n',v:t.valor}}if(t.tipo==='id'){this.i++;return{op:'v',v:t.valor}}this.come('(');const e=this.expr();this.come(')');return e}}
const evalua=(e,env)=>{switch(e.op){case'n':return e.v;case'v':return env[e.v]??0;case'+':return evalua(e.a,env)+evalua(e.b,env);case'-':return evalua(e.a,env)-evalua(e.b,env);case'*':return evalua(e.a,env)*evalua(e.b,env);default:return evalua(e.a,env)/(evalua(e.b,env)||1)}};
const h=(tag,props,...hijos)=>({tag,props:props||{},hijos:hijos.flat().map(x=>typeof x==='object'?x:{texto:String(x)}),key:props&&props.key});
function pinta(n){if(n.texto!==undefined)return n.texto.replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));const a=Object.entries(n.props).filter(([k,v])=>k!=='key'&&v!=null&&v!==false).map(([k,v])=>` ${k}="${v}"`).join('');return `<${n.tag}${a}>${n.hijos.map(pinta).join('')}</${n.tag}>`}
function difiere(a,b,ruta,out){if(a===b)return;if(!a||!b||a.tag!==b.tag||a.texto!==b.texto){out.push({ruta,tipo:'cambia',b});return}if(a.texto!==undefined)return;for(const k in b.props)if(a.props[k]!==b.props[k])out.push({ruta,tipo:'attr',k,v:b.props[k]});const m=Math.max(a.hijos.length,b.hijos.length);for(let i=0;i<m;i++)difiere(a.hijos[i],b.hijos[i],ruta+'/'+i,out)}
const lista=(n,s)=>h('ul',{class:'lista'},Array.from({length:n},(_,i)=>h('li',{key:i,class:i===s?'activo':'fila',title:'t'+(i%9)},h('b',null,'Elemento ',i),h('span',{hidden:i%3===0},(i*1.5).toFixed(2)))));
class Vec{constructor(x,y,z){this.x=x;this.y=y;this.z=z}suma(o){return new Vec(this.x+o.x,this.y+o.y,this.z+o.z)}por(k){return new Vec(this.x*k,this.y*k,this.z*k)}get largo(){return Math.hypot(this.x,this.y,this.z)}}
class Bola extends Vec{constructor(...a){super(...a);this.v=new Vec(rnd(),rnd(),rnd())}paso(dt){const q=this.suma(this.v.por(dt));this.x=q.x%50;this.y=q.y%50;this.z=q.z%50;return this}}
class LRU{constructor(n){this.n=n;this.m=new Map}get(k){const v=this.m.get(k);if(v===undefined)return;this.m.delete(k);this.m.set(k,v);return v}set(k,v){if(this.m.size>=this.n)this.m.delete(this.m.keys().next().value);this.m.set(k,v)}}
function*camina(n){if(!n)return;yield n;for(const c of n.hijos??[])yield*camina(c)}
const espera=v=>new Promise(r=>r(v));
async function carga(n){let s=0;for(let i=0;i<n;i++){const [a,b]=await Promise.all([espera(i),espera({v:i})]);s+=a+b.v}return s}
const matriz=(n)=>{const a=new Float64Array(n*n),b=new Float64Array(n*n),c=new Float64Array(n*n);for(let i=0;i<n*n;i++){a[i]=rnd();b[i]=i%7}for(let i=0;i<n;i++)for(let j=0;j<n;j++){let s=0;for(let k=0;k<n;k++)s+=a[i*n+k]*b[k*n+j];c[i*n+j]=s}return c[n]};
const crc=(b)=>{let c=~0;for(let i=0;i<b.length;i++){c^=b[i];for(let k=0;k<8;k++)c=c>>>1^(c&1?0xedb88320:0)}return~c>>>0};
let total=0;const e=new Emisor;e.on('x',(a,b)=>{total+=a+b});const quita=e.on('x',a=>{total-=a});
for(let v=0;v<60;v++){
  for(let i=0;i<120;i++){const t=lexico(`(a${i%5} + ${i}) * b - 12 / (c + ${i*3}) + valor_${i%7}*(2+3*x)`);total+=evalua(new Parser(t).expr(),{a0:1,a1:2,b:3,c:4,x:v})|0}
  let antes=lista(60,0);for(let i=1;i<8;i++){const ahora=lista(60+i%3,i),o=[];difiere(antes,ahora,'',o);total+=o.length;antes=ahora}total+=pinta(antes).length;for(const n of camina(antes))if(n.tag)total++;
  const bs=Array.from({length:40},()=>new Bola(rnd()*9,rnd()*9,rnd()*9));for(let i=0;i<30;i++)for(const b of bs)b.paso(.1);total+=bs.reduce((s,b)=>s+b.largo,0)|0;
  const c=new LRU(64);for(let i=0;i<900;i++){const k=`clave:${(i*7)%97}`;if(c.get(k)===undefined)c.set(k,{k,i})}total+=c.m.size;
  const g={};for(const p of 'el sol sale por el este y se pone por el oeste cada dia del ano sin faltar ninguno'.split(' '))(g[p.length]??=[]).push(p);total+=Object.keys(g).length;
  const datos=Array.from({length:300},(_,i)=>({id:i,nombre:`Usuario ${i%50}`,edad:18+(i*13)%60,activo:i%3>0,etiquetas:['a'+i%4,'b']}));
  const orden=datos.filter(d=>d.activo).map(({id,nombre,edad})=>({id,nombre,edad,grupo:edad>40?'mayor':'joven'})).sort((a,b)=>a.nombre.localeCompare?a.edad-b.edad||(a.nombre<b.nombre?-1:1):0);total+=orden.length;
  const copia=JSON.parse(JSON.stringify({pagina:v,datos:datos.slice(0,80),meta:{total:300,nulo:null,f:1.25,t:'con "comillas" y \n saltos'}}));total+=copia.datos.length;
  total+=matriz(24)|0;total+=crc(Uint8Array.from({length:1500},(_,i)=>i*31))&15;
  const url='https://ejemplo.test/ruta/larga?a=1&b=dos%20tres&lista=x,y,z#frag';const m=/^(\w+):\/\/([^/?#]+)([^?#]*)\??([^#]*)#?(.*)$/.exec(url);total+=Object.fromEntries(m[4].split('&').map(p=>p.split('=').map(decodeURIComponent))).b.length;
  total+='Lorem Ipsum-dolor sitAmet'.replace(/([a-z])([A-Z])/g,'$1_$2').toLowerCase().split(/[\s_-]+/).join('-').length;
  for(let i=0;i<300;i++)e.emit('x',i,1);try{new Parser(lexico('(1+')).expr()}catch(x){total+=x.message.length}
  const {a,...resto}={a:1,b:2,c:{d:3}};const s=new Set([...Object.keys(resto),...'abcabc']);total+=s.size;let txt='';for(let i=0;i<200;i++)txt+=String.fromCharCode(97+i%26);total+=txt.indexOf('xyz')+txt.trim().padStart(210,'.').length;
}
quita();carga(400*60).then(s=>print('hecho',total|0,s));

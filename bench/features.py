"""Can/cannot pages. Each one does the thing and checks its result, then sets window.verdict."""
import pages

PAGE = ("<!doctype html><meta charset=utf-8><title>feature</title><style>%s</style>%s<script>\n"
        "function done(v){window.verdict=String(v)}\n"
        "function need(c,m){if(!c)throw new Error(m)}\n"
        "(async function(){\n%s\n})().then(function(){done('yes')},function(e){done('no: '+(e&&e.message||e))});\n"
        "</script>")


def page(script, body="", style=""):
    return PAGE % (style, body, script)


def webgl(context):
    return page("""
var c=document.createElement('canvas');c.width=c.height=16;
var g=c.getContext('%s');need(g,'no context');
function shader(t,s){var o=g.createShader(t);g.shaderSource(o,s);g.compileShader(o);
need(g.getShaderParameter(o,g.COMPILE_STATUS),'shader');return o}
var p=g.createProgram();
g.attachShader(p,shader(g.VERTEX_SHADER,'attribute vec2 a;void main(){gl_Position=vec4(a,0,1);}'));
g.attachShader(p,shader(g.FRAGMENT_SHADER,'void main(){gl_FragColor=vec4(0,1,0,1);}'));
g.linkProgram(p);need(g.getProgramParameter(p,g.LINK_STATUS),'link');g.useProgram(p);
g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
var a=g.getAttribLocation(p,'a');g.enableVertexAttribArray(a);g.vertexAttribPointer(a,2,g.FLOAT,false,0,0);
g.drawArrays(g.TRIANGLES,0,3);
var out=new Uint8Array(4);g.readPixels(8,8,1,1,g.RGBA,g.UNSIGNED_BYTE,out);
need(out[1]>200&&out[0]<50,'pixel '+out.join());""" % context)


# key, label, page
FEATURES = [
    ("video", "<video> VP9 (WebM): decodes a frame", page("""
var v=document.createElement('video');v.muted=true;v.preload='auto';v.src='/clip.webm';document.body.appendChild(v);
await new Promise(function(ok,ko){v.onloadeddata=ok;v.onerror=function(){ko(new Error('media error'))};
setTimeout(function(){ko(new Error('timeout'))},8000);v.load()});
var c=document.createElement('canvas');c.width=64;c.height=48;var g=c.getContext('2d');g.drawImage(v,0,0,64,48);
var d=g.getImageData(32,24,1,1).data;need(v.videoWidth===64,'width '+v.videoWidth);
need(d[0]>150&&d[1]<80&&d[2]<80,'pixel '+d.join());""", "<body>")),
    ("audio", "<audio>: decodes a WAV", page("""
var a=new Audio();a.preload='auto';
await new Promise(function(ok,ko){a.onloadedmetadata=ok;a.onerror=function(){ko(new Error('media error'))};
setTimeout(function(){ko(new Error('timeout'))},8000);a.src='/tone.wav';a.load()});
need(Math.abs(a.duration-1)<0.1,'duration '+a.duration);""")),
    ("audio_play", "<audio>: playback advances (muted)", page("""
var a=new Audio('/tone.wav');a.muted=true;a.loop=true;
await Promise.race([a.play(),new Promise(function(_,ko){setTimeout(function(){ko(new Error('play pending'))},8000)})]);
for(var i=0;i<80&&!(a.currentTime>0.2);i++)await new Promise(function(r){setTimeout(r,100)});
need(a.currentTime>0.2,'currentTime '+a.currentTime);""")),
    ("webgl1", "WebGL 1: draws a triangle", webgl("webgl")),
    ("webgl2", "WebGL 2: draws a triangle", webgl("webgl2")),
    ("wasm", "WebAssembly", page("""
var bytes=new Uint8Array([0,97,115,109,1,0,0,0,1,7,1,96,2,127,127,1,127,3,2,1,0,7,7,1,3,97,100,100,0,0,
10,9,1,7,0,32,0,32,1,106,11]);
var m=await WebAssembly.instantiate(bytes);need(m.instance.exports.add(2,40)===42,'result');""")),
    ("canvas", "Canvas 2D", page("""
var c=document.createElement('canvas');c.width=c.height=64;var g=c.getContext('2d');
g.fillStyle='rgb(0,0,208)';g.beginPath();g.arc(32,32,20,0,7);g.fill();
var d=g.getImageData(32,32,1,1).data;need(d[2]===208&&d[0]===0,'pixel '+d.join());
need(g.getImageData(1,1,1,1).data[3]===0,'outside');g.font='20px sans-serif';
need(g.measureText('mmm').width>20,'text');""")),
    ("indexeddb", "IndexedDB", page("""
function wait(r){return new Promise(function(ok,ko){r.onsuccess=function(){ok(r.result)};
r.onerror=function(){ko(r.error)}})}
var open=indexedDB.open('bench',1);open.onupgradeneeded=function(){open.result.createObjectStore('s')};
var db=await wait(open);await wait(db.transaction('s','readwrite').objectStore('s').put({a:42},'k'));
var got=await wait(db.transaction('s').objectStore('s').get('k'));need(got.a===42,'value');db.close();""")),
    ("worker", "Dedicated workers", page("""
var w=new Worker('/worker.js');var got=await new Promise(function(ok,ko){w.onmessage=function(e){ok(e.data)};
w.onerror=function(){ko(new Error('worker error'))};setTimeout(function(){ko(new Error('timeout'))},8000);
w.postMessage(21)});need(got===42,'value '+got);""")),
    ("grid", "CSS grid", page("""
var b=document.getElementById('b').getBoundingClientRect();need(b.left===100&&b.width===200,
'box '+b.left+','+b.width);""", "<div id=g><i></i><i id=b></i></div>",
        "body{margin:0}#g{display:grid;grid-template-columns:100px 200px}i{height:10px}")),
    ("container", "CSS container queries", page("""
need(getComputedStyle(document.getElementById('t')).width==='123px','rule not applied');""",
        "<div id=o><div id=t></div></div>",
        "#o{container-type:inline-size;width:400px}@container (min-width:300px){#t{width:123px}}")),
    ("view_transition", "View transitions", page("""
need(document.startViewTransition,'missing');var ran=false;
var t=document.startViewTransition(function(){ran=true});
await Promise.race([t.finished,new Promise(function(_,ko){setTimeout(function(){ko(new Error('timeout'))},8000)})]);
need(ran,'callback');await t.ready;""", "<p>x</p>")),
    ("webaudio", "Web Audio: offline render", page("""
var c=new OfflineAudioContext(1,4410,44100);var o=c.createOscillator();o.connect(c.destination);o.start();
var b=await c.startRendering();var d=b.getChannelData(0);var m=0;for(var i=0;i<d.length;i++)m=Math.max(m,d[i]);
need(m>0.9,'peak '+m);""")),
]

WORKER = "onmessage=function(e){postMessage(e.data*2)}"

PDF_PIXELS = {(640, 360): pages.RED}

# Run in a reference engine to make the VP9 clip: a red canvas recorded for about a second.
RECORD = """(async function(){
var c=document.createElement('canvas');c.width=64;c.height=48;var g=c.getContext('2d');
var type='video/webm;codecs=vp9';if(!MediaRecorder.isTypeSupported(type))return '';
var parts=[],r=new MediaRecorder(c.captureStream(30),{mimeType:type});
r.ondataavailable=function(e){parts.push(e.data)};r.start();
for(var i=0;i<30;i++){g.fillStyle='rgb(208,0,0)';g.fillRect(0,0,64,48);await new Promise(function(f){setTimeout(f,33)})}
await new Promise(function(f){r.onstop=f;r.stop()});
var u=new Uint8Array(await new Blob(parts).arrayBuffer()),s='';for(var i=0;i<u.length;i++)s+=String.fromCharCode(u[i]);
return btoa(s)})()"""

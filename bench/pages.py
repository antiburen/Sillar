"""Every page the benchmark serves. All of it is generated here; nothing is downloaded or copied."""
import io
import math
import random
import struct
import wave
import zlib

PAGES_IN_SESSION = 200
HEAVY_ELEMENTS = 20000
RED, GREEN, BLUE, GREY = (208, 0, 0), (0, 128, 0), (0, 0, 208), (200, 200, 200)


def png(width, height, color):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = (b"\0" + bytes(color) * width) * height
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def read_pixels(data, points):
    """RGB at each (x, y) plus the image size. Raises ValueError on anything but a plain PNG."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    at, idat, palette, header = 8, [], None, None
    while at + 8 <= len(data):
        length, kind = struct.unpack(">I4s", data[at:at + 8])
        body = data[at + 8:at + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = body
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
        at += 12 + length
    width, height, depth, color, _, _, interlace = header
    if depth != 8 or interlace:
        raise ValueError("unsupported PNG layout")
    size = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[color]
    raw = zlib.decompress(b"".join(idat))
    stride = width * size
    last = max((y for x, y in points if x < width and y < height), default=-1)
    previous, found = bytearray(stride), {}
    for y in range(last + 1):
        start = y * (stride + 1)
        kind, row = raw[start], bytearray(raw[start + 1:start + 1 + stride])
        for i in range(stride):
            left = row[i - size] if i >= size else 0
            up = previous[i]
            corner = previous[i - size] if i >= size else 0
            if kind == 1:
                row[i] = (row[i] + left) & 255
            elif kind == 2:
                row[i] = (row[i] + up) & 255
            elif kind == 3:
                row[i] = (row[i] + (left + up) // 2) & 255
            elif kind == 4:
                p = left + up - corner
                pa, pb, pc = abs(p - left), abs(p - up), abs(p - corner)
                row[i] = (row[i] + (left if pa <= pb and pa <= pc else up if pb <= pc else corner)) & 255
        for x, py in points:
            if py == y and x < width:
                v = row[x * size:(x + 1) * size]
                if color == 3:
                    v = palette[v[0] * 3:v[0] * 3 + 3]
                elif color in (0, 4):
                    v = bytes([v[0]]) * 3
                found[(x, y)] = tuple(v[:3])
        previous = row
    return (width, height), found


def check_png(data, expected, size):
    """Gate for screenshots: the right size and the right color at every probe point."""
    got_size, found = read_pixels(data, list(expected))
    if got_size != size:
        raise ValueError("picture is %sx%s, wanted %sx%s" % (got_size + size))
    for point, color in expected.items():
        got = found.get(point)
        if got is None or any(abs(a - b) > 24 for a, b in zip(got, color)):
            raise ValueError("pixel %s is %s, wanted %s" % (point, got, color))


def box(x, y, w, h, color, extra=""):
    return ('<div %s style="position:fixed;left:%dpx;top:%dpx;width:%dpx;height:%dpx;'
            'background:rgb(%d,%d,%d)"></div>' % ((extra, x, y, w, h) + color))


HEAD = "<!doctype html><html><head><meta charset=utf-8><title>%s</title><style>%s</style></head><body>"
END = "</body></html>"

SMALL = (HEAD % ("small", "body{margin:0;font:16px sans-serif;background:#fff}p{margin:16px}")
         + "<p>A small page with a sentence, a box and a short script.</p>"
         + box(40, 100, 200, 100, RED) + box(300, 100, 200, 100, GREY, "id=b")
         + "<script>document.getElementById('b').style.background='rgb(0,128,0)'</script>" + END)
SMALL_PIXELS = {(140, 150): RED, (400, 150): GREEN, (900, 500): (255, 255, 255)}

SCRIPTED = (HEAD % ("scripted", "li{margin:2px}")
            + "<ul id=list></ul><p id=done>waiting</p><script>\n"
              "var list=document.getElementById('list'),sum=0;\n"
              "for(var i=0;i<500;i++){var li=document.createElement('li');li.textContent='item '+i;"
              "list.appendChild(li);sum+=i}\n"
              "document.getElementById('done').textContent='sum='+sum;\n</script>" + END)


def scripted_ok(text):
    if "sum=124750" not in text or text.count("<li") < 500:
        raise ValueError("the HTML does not show what the scripts built")


def session_page(i):
    rng = random.Random(i)
    words = "river stone lamp field orchard signal harbor copper meadow lantern".split()
    parts = [HEAD % ("page-%d" % i, "body{font:14px sans-serif;margin:8px}"
                     ".g{display:grid;grid-template-columns:repeat(4,1fr);gap:6px}"
                     ".f{display:flex;gap:4px}article{border:1px solid #999;padding:4px}")]
    parts.append("<h1>Page %d</h1><div class=g>" % i)
    values = []
    for k in range(40):
        values.append(rng.randrange(1000))
        parts.append('<article class=f><b data-v="%d">%s</b><span>%s</span></article>'
                     % (values[-1], rng.choice(words), " ".join(rng.choice(words) for _ in range(8))))
    parts.append("</div>")
    for k in range(3):
        parts.append('<img src="/img/%d-%d.png" width=64 height=48 alt="">' % (i, k))
    parts.append('<a href="/session/%d">next</a>' % ((i + 1) % PAGES_IN_SESSION))
    parts.append("<script>var s=0;document.querySelectorAll('b').forEach(function(e){s+=+e.dataset.v});"
                 "addEventListener('load',function(){var n=0;for(var m of document.images)n+=m.naturalWidth;"
                 "window.ready=%d+':'+s+':'+n})</script>" % i)
    return "".join(parts) + END, "%d:%d:%d" % (i, sum(values), 192)


def heavy_page():
    css = ("body{margin:0;font:12px/20px sans-serif}.grid{display:grid;grid-template-columns:repeat(8,150px);"
           "grid-auto-rows:20px}.c{display:flex;height:20px;overflow:hidden}.c span{margin-right:4px}"
           ".k0{background:rgb(208,0,0)}.k1{background:rgb(0,128,0)}.k2{background:rgb(0,0,208);color:#fff}")
    # html, head, meta, title, style, body, the grid, the marker and the script.
    fixed = 9
    cards, pad = divmod(HEAVY_ELEMENTS - fixed, 5)
    parts = [HEAD % ("heavy", css), "<div class=grid id=g>"]
    for n in range(cards):
        parts.append('<div class="c k%d"><span>a%d</span><span>b</span><span>c</span><span></span></div>'
                     % (n % 3, n % 100))
    rows = math.ceil(cards / 8)
    parts.append("</div>" + "<i></i>" * pad + box(1210, 660, 60, 40, GREY, "id=m"))
    parts.append("<script>if(document.getElementsByTagName('*').length===%d&&"
                 "document.getElementById('g').offsetHeight===%d)"
                 "document.getElementById('m').style.background='rgb(0,128,0)'</script>"
                 % (HEAVY_ELEMENTS, rows * 20))
    colors = (RED, GREEN, BLUE)
    probes = {(c * 150 + 140, r * 20 + 10): colors[(r * 8 + c) % 3]
              for r, c in ((0, 0), (0, 7), (1, 0), (17, 3), (34, 5))}
    probes[(1250, 690)] = GREEN
    return "".join(parts) + END, probes


# JavaScript cases: (name, body of a function returning a number, the same computation in Python).
def lcg(seed, count):
    x = seed
    for _ in range(count):
        x = x * 48271 % 2147483647
        yield x


def py_fib():
    a, b = 0, 1
    for _ in range(28):
        a, b = b, a + b
    return a


def py_sieve():
    n = 3000000
    composite = bytearray(n)
    for i in range(2, int(n ** 0.5) + 1):
        if not composite[i]:
            composite[i * i::i] = b"\1" * len(range(i * i, n, i))
    return n - 2 - sum(composite)


def py_sort():
    a = sorted(lcg(1, 200000))
    return sum(a[::1000])


def py_text():
    words = ["w%d" % (x % 5000) for x in lcg(7, 60000)]
    joined = " ".join(words)
    return len(joined) + sum(1 for w in joined.split(" ") if w.endswith("7"))


def py_trees():
    return 40 * (2 ** 15 - 1)


def py_json():
    return 10 * sum(i * 3 for i in range(5000))


def py_map():
    m = {}
    for x in lcg(3, 300000):
        key = "k%d" % (x % 1000)
        m[key] = m.get(key, 0) + 1
    return sum(v * int(k[1:]) for k, v in m.items())


def py_float():
    total = 0
    for py in range(150):
        for px in range(200):
            cr, ci, x, y, n = px / 80 - 2, py / 75 - 1, 0.0, 0.0, 0
            while n < 100 and x * x + y * y < 4:
                x, y, n = x * x - y * y + cr, 2 * x * y + ci, n + 1
            total += n
    return total


JS_CASES = [
    ("recursive calls", "function f(n){return n<2?n:f(n-1)+f(n-2)}return f(28)", py_fib),
    ("sieve, typed array", "var n=3000000,a=new Uint8Array(n),c=0;for(var i=2;i<n;i++){if(!a[i]){c++;"
     "for(var j=i*i;j<n;j+=i)a[j]=1}}return c", py_sieve),
    ("sort 200k numbers", "var a=[],x=1;for(var i=0;i<200000;i++){x=x*48271%2147483647;a.push(x)}"
     "a.sort(function(p,q){return p-q});var s=0;for(var i=0;i<a.length;i+=1000)s+=a[i];return s", py_sort),
    ("strings and regexp", "var a=[],x=7;for(var i=0;i<60000;i++){x=x*48271%2147483647;a.push('w'+x%5000)}"
     "var s=a.join(' ');return s.length+s.split(' ').filter(function(w){return /7$/.test(w)}).length", py_text),
    ("object allocation", "function make(d){return d?{l:make(d-1),r:make(d-1)}:{l:null,r:null}}"
     "function count(t){return t.l?1+count(t.l)+count(t.r):1}var s=0;for(var i=0;i<40;i++)s+=count(make(14));"
     "return s", py_trees),
    ("JSON round trip", "var o=[];for(var i=0;i<5000;i++)o.push({id:i,name:'n'+i,v:[i,i,i]});var s=0;"
     "for(var r=0;r<10;r++){for(var e of JSON.parse(JSON.stringify(o)))s+=e.v[0]+e.v[1]+e.v[2]}return s", py_json),
    ("Map with string keys", "var m=new Map(),x=3;for(var i=0;i<300000;i++){x=x*48271%2147483647;"
     "var k='k'+x%1000;m.set(k,(m.get(k)||0)+1)}var s=0;for(var [k,v] of m)s+=v*+k.slice(1);return s", py_map),
    ("floating point loop", "var t=0;for(var py=0;py<150;py++)for(var px=0;px<200;px++){var cr=px/80-2,"
     "ci=py/75-1,x=0,y=0,n=0;while(n<100&&x*x+y*y<4){var u=x*x-y*y+cr;y=2*x*y+ci;x=u;n++}t+=n}return t", py_float),
]


def js_page(index):
    return (HEAD % ("js", "") + "<pre id=out>running</pre><script>var t=performance.now();"
            "var r=(function(){%s})();var ms=performance.now()-t;"
            "document.getElementById('out').textContent='result='+r+' ms='+ms.toFixed(2)+' end'</script>"
            % JS_CASES[index][1] + END)


def tone_wav():
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(22050)
        w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(i * 440 * 2 * math.pi / 22050)))
                               for i in range(22050)))
    return out.getvalue()


def small_pdf():
    """One 960x540 pt page filled with red."""
    content = b"0.8157 0 0 rg 0 0 960 540 re f"
    objects = [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Kids[3 0 R]/Count 1>>",
               b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 960 540]/Contents 4 0 R>>",
               b"<</Length %d>>stream\n%s\nendstream" % (len(content), content)]
    out, offsets = bytearray(b"%PDF-1.4\n"), []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)

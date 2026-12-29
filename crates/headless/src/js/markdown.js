(function(){
  var out=[],size=0,MAX=200000,MAX_DEPTH=80;
  var SKIP={SCRIPT:1,STYLE:1,NOSCRIPT:1,TEMPLATE:1,HEAD:1,SVG:1,svg:1,IFRAME:1,BUTTON:1,INPUT:1,SELECT:1,TEXTAREA:1};
  function put(s){if(size<MAX){out.push(s);size+=s.length}}
  function href(a){var h=a.href;return h&&!/^(javascript|data):/i.test(h)&&h.length<500?h:''}
  function kids(n,pre,level){for(var c=n.firstChild;c&&size<MAX;c=c.nextSibling)walk(c,pre,level)}
  function walk(n,pre,level){
    if(level>MAX_DEPTH)return;
    if(n.nodeType===3){put(pre?n.nodeValue:n.nodeValue.replace(/\s+/g,' '));return}
    if(n.nodeType!==1||SKIP[n.tagName]||n.getAttribute('aria-hidden')==='true')return;
    var style=n.ownerDocument.defaultView.getComputedStyle(n);
    if(style.display==='none'||style.visibility==='hidden')return;
    var t=n.tagName,h=/^H([1-6])$/.exec(t);
    if(h){put('\n\n'+'#'.repeat(+h[1])+' ');kids(n,pre,level+1);put('\n\n');return}
    if(t==='BR'){put('\n');return}
    if(t==='HR'){put('\n\n---\n\n');return}
    if(t==='PRE'){put('\n\n```\n');kids(n,true,level+1);put('\n```\n\n');return}
    if(t==='CODE'&&!pre){put('`');kids(n,pre,level+1);put('`');return}
    if((t==='STRONG'||t==='B')&&!pre){put('**');kids(n,pre,level+1);put('**');return}
    if((t==='EM'||t==='I')&&!pre){put('*');kids(n,pre,level+1);put('*');return}
    if(t==='IMG'){if(n.alt)put('!['+n.alt+']('+(/^data:/i.test(n.src)?'':n.src.slice(0,500))+')');return}
    if(t==='A'){var u=href(n);if(u){put('[');kids(n,pre,level+1);put(']('+u+')')}else kids(n,pre,level+1);return}
    if(t==='LI'){put('\n- ');kids(n,pre,level+1);return}
    if(t==='TR'){put('\n|');kids(n,pre,level+1);return}
    if(t==='TD'||t==='TH'){put(' ');kids(n,pre,level+1);put(' |');return}
    if(t==='BLOCKQUOTE'){put('\n\n> ');kids(n,pre,level+1);put('\n\n');return}
    var block=!/^(inline|contents)/.test(style.display);
    if(block)put('\n');
    if(n.shadowRoot)kids(n.shadowRoot,pre,level+1);
    else if(t==='SLOT'&&n.assignedNodes().length){for(var g of n.assignedNodes())walk(g,pre,level+1)}
    else kids(n,pre,level+1);
    if(block)put('\n');
  }
  var main=document.querySelector('main,[role=main]');
  var root=main&&main.innerText.trim()?main:document.body||document.documentElement;
  if(root)walk(root,false,0);
  return out.join('').replace(/[ \t]+\n/g,'\n').replace(/\n[ \t]+(?=\n)/g,'\n').replace(/\n{3,}/g,'\n\n').trim()||'(no readable content)';
})()

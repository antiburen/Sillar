(function(){
  var refs=[],out=[],size=0,cut=false,MAX=90000,MAX_DEPTH=60;
  Object.defineProperty(window,'__sillarRefs',{value:refs,configurable:true,writable:true});
  var SKIP={SCRIPT:1,STYLE:1,NOSCRIPT:1,TEMPLATE:1,HEAD:1,META:1,LINK:1,TITLE:1};
  var TAGS={BUTTON:'button',SUMMARY:'button',SELECT:'combobox',TEXTAREA:'textbox',OPTION:'option',IMG:'img',H1:'heading',H2:'heading',H3:'heading',H4:'heading',H5:'heading',H6:'heading',UL:'list',OL:'list',LI:'listitem',TABLE:'table',TR:'row',TD:'cell',TH:'columnheader',NAV:'navigation',MAIN:'main',FORM:'form',HEADER:'banner',FOOTER:'contentinfo',ASIDE:'complementary',DIALOG:'dialog',IFRAME:'iframe'};
  var ACTS=/^(link|button|textbox|searchbox|checkbox|radio|combobox|slider|spinbutton|switch|tab|menuitem|menuitemcheckbox|menuitemradio|option|listbox|treeitem)$/;
  var NAMED=/^(link|button|heading|option|tab|menuitem|menuitemcheckbox|menuitemradio|switch|treeitem)$/;
  function clean(s,n){s=String(s||'').replace(/\s+/g,' ').trim();n=n||200;return s.length>n?s.slice(0,n)+'...':s}
  function role(e){
    var r=e.getAttribute('role');
    if(r)return r.split(' ')[0];
    var t=e.tagName;
    if(t==='A')return e.hasAttribute('href')?'link':'';
    if(t==='INPUT'){
      var k=e.type;
      if(k==='hidden')return '';
      if(k==='checkbox'||k==='radio')return k;
      if(k==='button'||k==='submit'||k==='reset'||k==='image'||k==='file')return 'button';
      return k==='range'?'slider':k==='number'?'spinbutton':k==='search'?'searchbox':'textbox';
    }
    return TAGS[t]||'';
  }
  function name(e,r){
    var by=e.getAttribute('aria-labelledby');
    if(by){
      var s=by.split(/\s+/).map(function(id){var x=e.ownerDocument.getElementById(id);return x?x.textContent:''}).join(' ');
      if(clean(s))return clean(s);
    }
    var a=e.getAttribute('aria-label');
    if(clean(a))return clean(a);
    if(e.labels&&e.labels.length&&!NAMED.test(r))return clean(e.labels[0].textContent);
    if(e.tagName==='INPUT'&&r==='button')return clean(e.value||e.alt||e.title||e.type);
    if(e.tagName==='IMG')return clean(e.alt||e.title);
    if(NAMED.test(r)){
      var s2=clean(e.innerText!==undefined?e.innerText:e.textContent);
      if(s2)return s2;
      var img=e.querySelector('img[alt]');
      return clean(img&&img.alt||e.title);
    }
    if(ACTS.test(r))return clean(e.placeholder||e.title||e.getAttribute('name'));
    return clean(e.title);
  }
  function line(depth,text){
    if(cut)return;
    var l='  '.repeat(Math.min(depth,20))+'- '+text;
    size+=l.length+1;
    if(size>MAX){cut=true;out.push('[snapshot truncated: use read_page or scroll]');return}
    out.push(l);
  }
  var run={at:-1,depth:0,text:''};
  function say(depth,t){
    if(!cut&&run.at===out.length-1&&run.depth===depth&&run.text.length<500){
      run.text+=' '+t;
      size+=t.length+1;
      out[run.at]='  '.repeat(Math.min(depth,20))+'- text: '+JSON.stringify(run.text);
      return;
    }
    line(depth,'text: '+JSON.stringify(t));
    run={at:out.length-1,depth:depth,text:t};
  }
  function children(n,depth,quiet,level){
    for(var c=n.firstChild;c&&!cut;c=c.nextSibling)walk(c,depth,quiet,level);
  }
  // Los textos de un mismo parrafo van juntos; los de dos bloques, no.
  function walk(n,depth,quiet,level){
    var block=n.nodeType===1&&!SKIP[n.tagName]&&!/^(inline|contents)/.test(n.ownerDocument.defaultView.getComputedStyle(n).display);
    if(block)run.at=-1;
    visit(n,depth,quiet,level);
    if(block)run.at=-1;
  }
  function visit(n,depth,quiet,level){
    if(cut||level>MAX_DEPTH)return;
    if(n.nodeType===3){
      var t=clean(n.nodeValue,500);
      if(t&&!quiet)say(depth,t);
      return;
    }
    if(n.nodeType!==1||SKIP[n.tagName]||n.getAttribute('aria-hidden')==='true')return;
    var style=n.ownerDocument.defaultView.getComputedStyle(n);
    if(style.display==='none')return;
    var seen=style.visibility!=='hidden';
    var r=seen?role(n):'';
    var acts=seen&&(ACTS.test(r)||n.onclick!==null||n.getAttribute('contenteditable')===''||n.getAttribute('contenteditable')==='true'||(n.hasAttribute('tabindex')&&n.tabIndex>=0));
    var emit=seen&&(acts||(r&&r!=='generic'&&r!=='presentation'&&r!=='none'));
    var inner=quiet||!seen;
    if(emit){
      var label=name(n,r),s=r||'generic';
      if(label)s+=' '+JSON.stringify(label);
      if(acts){refs.push(n);s+=' [ref=e'+refs.length+']'}
      if(r==='heading')s+=' [level='+(n.getAttribute('aria-level')||n.tagName.slice(1))+']';
      if(n.checked===true&&(r==='checkbox'||r==='radio'||r==='switch')||n.getAttribute('aria-checked')==='true')s+=' [checked]';
      if(n.disabled===true||n.getAttribute('aria-disabled')==='true')s+=' [disabled]';
      var x=n.getAttribute('aria-expanded');if(x)s+=' [expanded='+x+']';
      if(n.getAttribute('aria-selected')==='true')s+=' [selected]';
      if(n.tagName==='A'&&n.href)s+=' -> '+clean(n.getAttribute('href'),150);
      if((n.tagName==='INPUT'||n.tagName==='TEXTAREA')&&r!=='button'&&r!=='checkbox'&&r!=='radio'){
        if(n.type==='password'){if(n.value)s+=' value=(hidden)'}
        else if(n.value)s+=' value='+JSON.stringify(clean(n.value));
      }
      line(depth,s);
      if(NAMED.test(r)&&label)inner=true;
      depth++;
    }
    if(n.tagName==='SELECT'){
      var opts=n.options;
      for(var i=0;i<opts.length&&i<50;i++)line(depth,'option '+JSON.stringify(clean(opts[i].label,80))+(opts[i].selected?' [selected]':''));
      if(opts.length>50)line(depth,'('+(opts.length-50)+' more options)');
      return;
    }
    if(n.tagName==='IFRAME'){
      var d=null;try{d=n.contentDocument}catch(e){}
      if(d&&d.body)walk(d.body,depth,inner,level+1);
      else line(depth,'(frame of another origin: '+clean(n.src,150)+')');
      return;
    }
    if(n.shadowRoot){children(n.shadowRoot,depth,inner,level+1);return}
    if(n.tagName==='SLOT'){
      var given=n.assignedNodes();
      if(given.length){for(var g of given)walk(g,depth,inner,level+1);return}
    }
    children(n,depth,inner,level+1);
  }
  if(document.documentElement)walk(document.body||document.documentElement,0,false,0);
  return out.join('\n')||'(empty page)';
})()

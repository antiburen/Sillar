function(n){
  var list=window.__sillarRefs,e=list&&list[n-1];
  if(!e||!e.isConnected)return '!gone';
  e.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
  var r=e.getClientRects()[0]||e.getBoundingClientRect();
  if(!r.width&&!r.height)return '!hidden';
  var x=r.left+r.width/2,y=r.top+r.height/2,w=e.ownerDocument.defaultView;
  while(w&&w!==window&&w.frameElement){
    var f=w.frameElement.getBoundingClientRect();
    x+=f.left+w.frameElement.clientLeft;
    y+=f.top+w.frameElement.clientTop;
    w=w.parent;
  }
  return x+','+y;
}

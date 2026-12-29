function(n,values){
  var list=window.__sillarRefs,e=list&&list[n-1];
  if(!e||!e.isConnected)return '!it is not on the page any more; take a new snapshot';
  if(e.tagName!=='SELECT')return '!it is not a <select>';
  if(e.disabled)return '!it is disabled';
  var chosen=[];
  for(var v of values){
    var o=Array.from(e.options).find(function(o){return o.value===v||o.label.trim()===v.trim()});
    if(!o)return '!there is no option '+JSON.stringify(v);
    chosen.push(o);
  }
  if(!e.multiple&&chosen.length!==1)return '!it takes exactly one value';
  if(e.multiple)for(var x of e.options)x.selected=chosen.includes(x);
  else e.selectedIndex=chosen[0].index;
  e.dispatchEvent(new Event('input',{bubbles:true}));
  e.dispatchEvent(new Event('change',{bubbles:true}));
  return chosen.map(function(o){return o.label}).join(', ');
}

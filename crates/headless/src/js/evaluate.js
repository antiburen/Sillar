(function(){
  var show=function(v){
    if(v===undefined)return 'undefined';
    if(typeof v==='function'||typeof v==='symbol'||typeof v==='bigint')return String(v);
    if(typeof Node==='function'&&v instanceof Node)return v.outerHTML||v.textContent;
    try{var s=JSON.stringify(v);return s===undefined?String(v):s}catch(e){return String(v)}
  };
  var fail=function(e){window.__sillarE='!'+String(e&&e.stack||e)};
  window.__sillarE=null;
  try{
    Promise.resolve(__VALUE__).then(function(r){try{window.__sillarE='='+show(r)}catch(e){fail(e)}},fail);
  }catch(e){fail(e)}
  return 'ok';
})()

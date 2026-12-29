function(n,replace){
  var list=window.__sillarRefs,e=list&&list[n-1];
  if(!e||!e.isConnected)return 'gone';
  var tag=e.tagName;
  if(tag==='SELECT'||e.disabled||e.readOnly)return 'no';
  if(tag!=='INPUT'&&tag!=='TEXTAREA'&&!e.isContentEditable&&!e.querySelector('input,textarea'))return 'no';
  if(tag==='INPUT'&&/^(button|submit|reset|checkbox|radio|file|image|range|color)$/.test(e.type))return 'no';
  if(e.ownerDocument.activeElement!==e)e.focus();
  if(replace){
    var field=tag==='INPUT'||tag==='TEXTAREA'||e.isContentEditable?e:e.ownerDocument.activeElement;
    if(field.select)field.select();
    else field.ownerDocument.defaultView.getSelection().selectAllChildren(field);
  }
  return 'ok';
}

(async()=>{
const R=[];const ok=(n,c)=>R.push((c?'PASS ':'FAIL ')+n);
const byText=(t,scope='#app')=>[...document.querySelectorAll(scope+' button')].find(b=>b.textContent.trim().toLowerCase()===t.toLowerCase());
const click=(sel,label)=>{const e=typeof sel==='string'?document.querySelector(sel):sel;if(!e)throw new Error('missing element: '+(label||sel));e.click()};
const txt=()=>document.querySelector('#app').innerText;
window.__errs=[];window.addEventListener('error',e=>window.__errs.push(e.message));
try{
// 1 needs-you: option -> confirm -> send
applyScen('needs');
ok('needs card shown',!!document.querySelector('#needs'));
ok('rail badge 2',document.querySelector('.room.sel .mk.n').textContent==='2');
click(byText('Wait'),'Wait');ok('confirm panel',!!document.querySelector('.confirm')&&txt().includes('will be posted'));
click(byText('Send'),'Send');ok('ask removed after send',A().asks.length===1&&A().msgs.at(-1).user===1);
click(byText('Dismiss'),'Dismiss');ok('needs card gone when no asks',!document.querySelector('#needs'));
ok('header primary returns (Pause)',!!byText('Pause observer'));
// 2 posting off hides reply/composer
applyScen('needs');A().sends=false;render();
ok('posting off: no composer',!document.querySelector('#draft'));
ok('posting off: no Reply/option buttons',!byText('Reply')&&!byText('Wait'));
ok('posting off: Dismiss still there',!!byText('Dismiss'));
// 3 arm flow
applyScen('off');ok('Arm button present',!!byText('Arm observer'));
click(byText('Arm observer'),'Arm');ok('arm sheet',!!document.querySelector('.sheet'));
click(byText('Arm on latest request'),'armgo');ok('now armed, Arm gone, Pause shown',room().armed&&!byText('Arm observer')&&!!byText('Pause observer'));
// 4 pause -> arm again
click(byText('Pause observer'),'Pause');ok('paused -> Arm again',!!byText('Arm again'));
// 5 trouble
applyScen('trouble');ok('no header primary while held',!document.querySelector('.hact .btn'));
click(byText('Resume rounds — I fixed it'),'Resume');ok('resumed: held false, header primary back',A().trouble.held===false&&!!document.querySelector('.hact .btn'));
// 6 holding
applyScen('holding');click(byText('Or ask Hermes to retry it…'),'retry');ok('retry confirm',txt().includes('run that turn again'));
click(byText('Ask Hermes to retry'),'retryyes');ok('stalled cleared',!A().stalled);
applyScen('holdingdesk');ok('desktop-only hold: no action buttons',!byText('Carry on without it')&&txt().includes('Decide it in Hermes Desktop'));
// 7 rounds
applyScen('rounds');click(byText('Allow +10 more'),'allow');ok('cap 30',A().rounds.cap===30);
// 8 ask chair
applyScen('working');click(byText('Ask the Chair for an update…'),'ask');click(byText('Send the request'),'askyes');ok('waiting line replaces button',txt().includes('waiting for the answer')&&!byText('Ask the Chair for an update…'));
// 9 mirror
applyScen('mirror');ok('mirror: single transcript tab',document.querySelectorAll('.tab').length===1);
ok('mirror: no composer/filters/arm',!document.querySelector('#draft')&&!document.querySelector('.filters')&&!byText('Arm observer'));
ok('mirror: import in header',!!byText('Import as hosted room'));
click(byText('Import as hosted room'),'import');ok('import form',S.form&&S.form.mode==='import'&&txt().includes('Chat history is not copied'));
// 10 form
applyScen('newform');ok('no +New room in rail while creating',!document.querySelector('.railfoot'));
ok('Create hidden until valid',!byText('Create room'));
const nm=document.querySelector('#f-name');nm.value='Hotfix room';nm.dispatchEvent(new Event('input',{bubbles:true}));
ok('board slug follows name',document.querySelector('#f-slug').value==='parliament-hotfix-room');
['forge','scout'].forEach((p,i)=>{const s=document.querySelectorAll('select[data-f=profile]')[i];s.value=p;s.dispatchEvent(new Event('change',{bubbles:true}))});
ok('handles autofilled -> Create visible',!!byText('Create room'));
click(byText('Create room'),'create');ok('room created + selected',S.rooms.some(r=>r.name==='Hotfix room')&&S.sel==='hosted:hotfix-room'&&!S.form);
ok('new room: posting off, observer off',room().sends===false&&!room().armed);
// 11 remove
applyScen('remove');ok('remove confirm hidden until typed',!byText('Remove this room for good'));
const ty=document.querySelector('#rm-typed');ty.value='Release council';ty.dispatchEvent(new Event('input',{bubbles:true}));
ok('remove shows when name matches',!!byText('Remove this room for good'));
click(byText('Remove this room for good'),'removego');ok('room removed',!S.rooms.some(r=>r.name==='Release council'));
// 12 engine states
applyScen('failed');ok('failed: no new room, no list',!document.querySelector('.railfoot')&&!document.querySelector('.room'));
applyScen('reconnecting');ok('reconnecting: no composer, no header primary',!document.querySelector('#draft')&&!document.querySelector('.hact .btn'));
applyScen('norooms');ok('no rooms: single New room CTA',txt().includes('Start a')&&!!byText('New room'));
// 13 transcript
applyScen('transcript');ok('transcript has new marker',!!document.querySelector('.newmark'));
click(byText('Show full message'),'expand');ok('long message expands',txt().includes('rehearse the swap'));
click(byText('Chair','.filters'),'chair filter');ok('chair filter',document.querySelectorAll('.msg').length===2);
click(byText('Mark all read'),'markread');ok('unread cleared',A().unread===0&&!document.querySelector('.newmark'));
// 14 composer
applyScen('working');ok('no send button when empty',!document.querySelector('#sendbtn'));
const d=document.querySelector('#draft');d.value='hello';d.dispatchEvent(new Event('input',{bubbles:true}));ok('send appears',!!document.querySelector('#sendbtn'));
click('#sendbtn');ok('sent',A().msgs.at(-1).text==='hello');
// 15 registry vs DOM, all scenarios, both themes irrelevant
const bad=[];
for(const [g,l] of SCEN) for(const [id] of l){applyScen(id);const c=ctx();
  const chk=(k,sel)=>{const v=REG[k].f(c);const has=!!document.querySelector('#app '+sel);if(REG[k].pages.includes(c.page)&&v!==has) bad.push(id+':'+k+' reg='+v+' dom='+has)};
  chk('cmp.compose','#draft');chk('tx.filters','.filters');
  chk('obs.remove','[data-act=removeopen]');chk('obs.stop','[data-act=stop]');chk('obs.check','[data-act=check]');chk('obs.adopt','#adopt');chk('obs.link','.code');
  chk('sum.resume','[data-act=resume]');chk('sum.allow','[data-act=allow]');chk('sum.askchair','[data-act=ask]');chk('sum.retry','[data-act=retry]');
  chk('hdr.import','.hact [data-act=import]');chk('rail.new','.railfoot');chk('sum.needs','#needs');
}
ok('registry matches DOM in all '+SCEN.reduce((a,[,l])=>a+l.length,0)+' scenarios '+JSON.stringify(bad),bad.length===0);
}catch(e){R.push('EXCEPTION '+e.message)}
ok('no JS errors '+JSON.stringify(window.__errs),window.__errs.length===0);
return R.join('\n');
})()

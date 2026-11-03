(async()=>{
const R=[];const ok=(n,c)=>R.push((c?'PASS ':'FAIL ')+n);
const byText=(t,scope='#app')=>[...document.querySelectorAll(scope+' button')].find(b=>b.textContent.trim().toLowerCase()===t.toLowerCase());
const click=(sel,label)=>{const e=typeof sel==='string'?document.querySelector(sel):sel;if(!e)throw new Error('missing element: '+(label||sel));e.click()};
const txt=()=>document.querySelector('#app').innerText;
const A_=()=>roomA();
const W=document.querySelector('#frame').getBoundingClientRect().width, WIDE=W>=960;
window.__errs=[];window.addEventListener('error',e=>window.__errs.push(e.message));
try{
R.push('-- frame width '+W+' ('+(WIDE?'split view':'single pane')+')');
// A. the app exposes no state controls
jump('working');
ok('no sim/state controls inside the app',!document.querySelector('#app [data-act=ev],#app [data-act=theme],#app [data-act=phone],#app [data-act=jump]'));
ok('no filter chips anywhere',!document.querySelector('#app .fchip,#app .filters'));
// B. events drive state, screen follows
jump('home');
if(!WIDE) ok('narrow home = rooms list only',getComputedStyle(document.querySelector('.main')).display==='none'&&getComputedStyle(document.querySelector('.rail')).display!=='none');
else ok('wide home = rooms + empty main',getComputedStyle(document.querySelector('.rail')).display!=='none'&&getComputedStyle(document.querySelector('.main')).display!=='none');
S.sel='hosted:a';render();
ok('calm: Pause is the only primary, no loud block',!!byText('Pause observer')&&!document.querySelector('#app .block.hot'));
fire('councilAsks');
ok('event -> needs block appears',!!document.querySelector('.block.hot')&&txt().includes('2 questions'));
ok('event -> header primary disappears',!byText('Pause observer'));
S.sel=null;render();ok('rooms list: row turns hot',!!document.querySelector('.room.hot'));S.sel='hosted:a';render();
fire('revokeSends');
ok('posting revoked -> answer buttons + composer vanish, Dismiss stays',!byText('Reply')&&!byText('Wait')&&!document.querySelector('#draft')&&!!byText('Dismiss'));
fire('allowSends');ok('posting allowed -> they return',!!byText('Reply')&&!!byText('Wait')&&!!document.querySelector('#draft'));
click(byText('Wait'),'Wait');ok('confirm panel',txt().includes('will be posted'));
click(byText('Send'),'Send');ok('answered ask removed',A_().asks.length===1);
click(byText('Dismiss'),'Dismiss');ok('no asks -> calm again',!document.querySelector('.block.hot')&&!!byText('Pause observer'));
fire('memberFails');ok('trouble: Resume rounds, no header primary',!!byText('Resume rounds — I fixed it')&&!byText('Pause observer'));
click(byText('Resume rounds — I fixed it'),'resume');ok('resumed -> Pause back',!!byText('Pause observer'));
fire('memberOk');
fire('hermesHolds');ok('holding: carry on + retry offered',!!byText('Carry on without it')&&!!byText('Or ask Hermes to retry…'));
click(byText('Or ask Hermes to retry…'),'retry');click(byText('Ask Hermes to retry'),'retryyes');ok('hold cleared',!A_().stalled);
fire('holdDesktop');ok('Desktop-only hold: zero buttons, plain instruction',!byText('Carry on without it')&&txt().includes('Decide it in Hermes Desktop'));fire('holdClears');
fire('cardStuck');click(byText('Carry on without it'),'release');ok('released -> Wait for it again',!!byText('Wait for it again'));fire('cardFree');
fire('roundsCap');click(byText('Allow +10 more'),'allow');ok('allowance raised, block gone',A_().rounds.cap===30&&!document.querySelector('.alert'));
click(byText('Ask the Chair for an update…'),'ask');click(byText('Send the request'),'askyes');ok('waiting line replaces the ask link',txt().includes('waiting for the answer')&&!byText('Ask the Chair for an update…'));
fire('hermesReconnecting');ok('connection drop: composer, primary, ask-link gone',!document.querySelector('#draft')&&!byText('Pause observer')&&!byText('Ask the Chair for an update…'));
fire('hermesUp');
// C. pages
click('[data-act=page][data-id=observer]','observer row');
ok('observer: valid controls only',!!byText('Pause observer')&&!!byText('Check now')&&!!byText('Stop discussion')&&!byText('Arm observer'));
click(byText('Pause observer'),'pause');
ok('paused -> Arm again; Pause/Check/Stop and cards drawer gone',!!byText('Arm again')&&!byText('Pause observer')&&!byText('Check now')&&!byText('Stop discussion')&&!txt().includes('Linked cards'));
click(byText('Arm again'),'arm');click(byText('Arm on latest request'),'armgo');ok('re-armed',room().armed);
click(byText('Remove this room…'),'remove');ok('remove confirm button absent until typed',!byText('Remove this room for good'));
const ty=document.querySelector('#rm-typed');ty.value='Release council';ty.dispatchEvent(new Event('input',{bubbles:true}));ok('appears on exact name',!!byText('Remove this room for good'));
click(byText('Remove this room for good'));ok('room removed',!S.rooms.some(r=>r.name==='Release council')&&S.sel===null);
// D. mirror + import
jump('mirror');ok('mirror: import only; no composer / observer row / arm',!!byText('Import as hosted room')&&!document.querySelector('#draft')&&!document.querySelector('[data-act=page][data-id=observer]')&&!byText('Arm observer'));
click(byText('Import as hosted room'));ok('import form with note',S.form&&S.form.mode==='import'&&txt().includes('Chat history is not copied'));
// E. new room form
jump('newform');ok('Create hidden until valid; hint shown',!byText('Create room')&&txt().includes('Name the room'));
const nm=document.querySelector('#f-name');nm.value='Hotfix room';nm.dispatchEvent(new Event('input',{bubbles:true}));
ok('board slug follows name',document.querySelector('#f-slug').value==='parliament-hotfix-room');
['forge','scout'].forEach((p,i)=>{const s=document.querySelectorAll('select[data-f=profile]')[i];s.value=p;s.dispatchEvent(new Event('change',{bubbles:true}))});
ok('handles autofilled -> Create appears',!!byText('Create room'));
click(document.querySelector('[data-act=tglboard]'));ok('board switch off -> board field gone',!document.querySelector('#f-slug'));
click(byText('Create room'));ok('room created + selected, posting off, observer off',S.sel==='hosted:hotfix-room'&&room().sends===false&&!room().armed&&!!byText('Arm observer'));
// F. transcript
jump('transcript');ok('transcript: new marker, no filters',!!document.querySelector('.newmark')&&!document.querySelector('.filters'));
click(byText('Show full message'));ok('long message expands',txt().includes('rehearse the swap'));
click(byText('Mark all read'));ok('unread cleared',A_().unread===0&&!document.querySelector('.newmark'));
// G. composer
jump('working');ok('composer present, Send absent while empty',!!document.querySelector('#draft')&&!document.querySelector('#sendbtn'));
const d=document.querySelector('#draft');d.value='hello';d.dispatchEvent(new Event('input',{bubbles:true}));ok('Send appears with text',!!document.querySelector('#sendbtn'));
click('#sendbtn');ok('sent',A_().msgs.at(-1).text==='hello');
// H. connection screens
jump('starting');ok('starting: single message screen, no rooms/actions',!document.querySelector('.room')&&!document.querySelector('#app .btn')&&txt().includes('Starting'));
jump('failed');ok('failed: no rooms, no new-room',!document.querySelector('.room')&&!document.querySelector('.newrow'));
jump('norooms');ok('no rooms: one New room button',txt().includes('Start a')&&!!byText('New room'));
// I. layout: tap targets + overflow, in every key state
const small=[],over=[];
for(const name of ['home','working','needs','trouble','holding','stuck','rounds','mirror','transcript','observer','newform','importform','arm','remove']){
  jump(name);
  document.querySelectorAll('#app .btn,#app .navrow,#app .room,#app .back,#app .newrow,#app .switch,#app .linkbtn,#app select,#app input[type=text]').forEach(e=>{
    const r=e.getBoundingClientRect();if(r.width===0||r.height===0)return;
    if(r.height<43.5) small.push(name+':'+(e.textContent||e.id).trim().slice(0,22)+' '+Math.round(r.height)+'px');
  });
  document.querySelectorAll('#app .scroll').forEach(e=>{if(e.scrollWidth>e.clientWidth+1)over.push(name+' scrollW '+e.scrollWidth+'>'+e.clientWidth)});
}
ok('every tap target >= 44px high '+JSON.stringify(small.slice(0,6)),small.length===0);
ok('no horizontal overflow in any page '+JSON.stringify(over),over.length===0);
// J. registry == DOM in every jump state
const bad=[];
for(const name of Object.keys(JUMP)){jump(name);const c=ctx();
  const conn=document.querySelector('#app').dataset.view==='conn';const chk=(k,sel)=>{if(conn||!REG[k].pages.includes(c.page))return;const v=REG[k].f(c),has=!!document.querySelector('#app '+sel);if(v!==has)bad.push(name+':'+k+' reg='+v+' dom='+has)};
  chk('home.new','.newrow');chk('room.composer','#draft');chk('room.needs','.block.hot');chk('room.resume','[data-act=resume]');chk('room.allow','[data-act=allow]');
  chk('room.askchair','[data-act=ask]');chk('room.retry','[data-act=retry]');chk('room.carry','[data-act=carry]');chk('room.stuck','[data-act=release],[data-act=wait]');
  chk('obs.check','[data-act=check]');chk('obs.stop','[data-act=stop]');chk('obs.remove','[data-act=removeopen]');chk('obs.cards','#adopt,details.disc');
  chk('tx.read','[data-act=markread]');chk('room.nav.observer','[data-act=page][data-id=observer]');
}
ok('registry matches DOM in all '+Object.keys(JUMP).length+' states '+JSON.stringify(bad),bad.length===0);
}catch(e){R.push('EXCEPTION '+e.message)}
ok('no JS errors '+JSON.stringify(window.__errs),window.__errs.length===0);
return R.join('\n');
})()

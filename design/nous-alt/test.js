(async()=>{
const R=[];const ok=(n,c)=>R.push((c?'PASS ':'FAIL ')+n);
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const byText=(t,scope='#app')=>[...document.querySelectorAll(scope+' button')].find(b=>(b.getAttribute('aria-label')||b.textContent).trim().toLowerCase()===t.toLowerCase());
const click=(sel,label)=>{const e=typeof sel==='string'?document.querySelector(sel):sel;if(!e)throw new Error('missing element: '+(label||sel));e.click()};
const norm=s=>s.toLowerCase().replace(/\s+/g,' ');
const has=s=>norm(document.querySelector('#app').textContent).includes(norm(s));
const txt=()=>document.querySelector('#app').innerText;
const q=s=>document.querySelector('#app '+s);
const A_=()=>roomA();
const SCREENS=[['room',false],['room',true],['summary',false],['observer',false]];
const toSummary=()=>{S.page='summary';render()},toChat=()=>{S.page='room';S.chat=true;render()};
const W=document.querySelector('#frame').getBoundingClientRect().width,WIDE=W>=960;
const typeIn=(el,v)=>{el.value=v;el.dispatchEvent(new Event('input',{bubbles:true}))};
window.__errs=[];window.addEventListener('error',e=>window.__errs.push(e.message));
const seenIds=new Set(),seenSel=new Set();
const APP=window.APP||{selftest_selectors:[]};
function collect(){
  document.querySelectorAll('#app [data-appid]').forEach(e=>e.dataset.appid.split(/\s+/).forEach(t=>seenIds.add(t)));
  document.querySelectorAll('#app [id]').forEach(e=>seenIds.add(e.id)); // plain ids that match app ids too
  for(const s of APP.selftest_selectors){try{const c=s.replace(/#([\w-]+)/g,'[data-appid~="$1"]');if(document.querySelector('#app '+c))seenSel.add(s)}catch(e){}}
}
try{
R.push('-- frame width '+W+' ('+(WIDE?'split view':'single pane')+')');

/* A. the app exposes no state controls */
jump('working');
ok('A1 no sim/state controls inside the app',!q('[data-act=ev],[data-act=theme],[data-act=phone]'));
ok('A2 no filter chips',!q('.fchip,.filters'));

/* B1. Arm / Check now / Stop reachable whenever the app allows them */
jump('offquestion');
ok('B1 unarmed room with an open question: room page has no header button (the question owns the page)',!q('.hact'));
S.page='observer';render();
ok('B1 …but the Observer page still offers Arm',!!byText('Arm observer'));
ok('B1 …and Check now',!!byText('Check now'));
ok('B1 …and Stop discussion when posting is on',!!byText('Stop discussion (native)'));
ok('B1 …and no Pause (not armed)',!byText('Pause observer'));
jump('off');S.page='observer';render();ok('B1 posting off + unarmed: Arm and Check now, no Stop',!!byText('Arm observer')&&!!byText('Check now')&&!byText('Stop discussion (native)'));
ok('B1 posting-off explanation with --allow-sends is drawn',has('--allow-sends'));

/* B2. Allow +N independent of other states; no-limit cap */
jump('roundsquestion');
ok('B2 cap reached while a question is open: Allow +10 is still there',!!byText('Allow +10 more'));
jump('rounds');click(byText('Allow +10 more'),'allow');ok('B2 allowing raises the cap and removes the block',A_().rounds.cap===30&&!q('[data-appid=rounds-block]'));
jump('unlimited');toSummary();ok('B2 no limit: "(no limit)" line, no allowance block',has('(no limit)')&&!q('[data-appid=rounds-block]'));

/* B3. persistent notice + send outcomes */
jump('working');
fire('nextSendUncertain');
const d0=q('#draft');typeIn(d0,'ship it');click('#sendbtn');
ok('B3 not confirmed: persistent notice, draft kept, nothing posted',has('Sending the same text again will not duplicate it')&&q('#draft').value==='ship it'&&A_().msgs.at(-1).text!=='ship it');
await sleep(2600);ok('B3 notice is still there 2.6 s later (no toast timeout)',!!q('[data-appid=notice]'));
S.page='transcript';render();ok('B3 notice survives page change',!!q('[data-appid=notice]'));
S.page='room';render();click('#sendbtn');
ok('B3 retry sends once; draft cleared; notice "Sent."',A_().msgs.filter(m=>m.text==='ship it').length===1&&q('#draft').value===''&&has('Sent.'));
fire('nextSendRejected');typeIn(q('#draft'),'again');click('#sendbtn');ok('B3 rejected: reason shown, draft kept',has('Not sent:')&&q('#draft').value==='again');
click(byText('Dismiss','[data-appid=notice]'),'dismiss notice');ok('B3 notice can be dismissed',!q('[data-appid=notice]'));

/* B4. states the app has */
jump('fulfilled');ok('B4 Fulfilled: sentence + Arm again',has('Fulfilled')&&!!byText('Arm again'));
jump('stopped');ok('B4 Stopped: sentence + Arm again',has('Stopped')&&!!byText('Arm again'));
jump('paused');toChat();ok('B4 Paused still distinct',has('Paused')&&!!byText('Arm again'));toSummary();ok('B4 Paused sentence on the summary',has('The observer sends nothing until you arm it again'));
jump('owner');ok('B4 ownership unverified: block explaining the app only reads; Observer row flags it',!!q('[data-appid=owner-unverified]')&&has('Nothing will be sent automatically'));
jump('savefail');S.page='observer';render();ok('B4 save failure / read failures / unsent root shown in Details',has('last save failed')&&has('Read failures')&&has('NOT sent'));
jump('roomloading');ok('B4 room loading: title + Loading…, no controls',has('Loading…')&&!q('.btn')&&!q('#draft'));
jump('roomfailed');ok('B4 room failed: error text, no controls',has('groups.state timed out')&&!q('.btn')&&!q('#draft'));
jump('holding');click(byText('Carry on without it'),'carry');ok('B4 carry on moves the turn to "ignored" and offers Hold for it again',!!byText('Hold for it again')&&!q('[data-appid=stalled]')&&has('Carrying on without that turn'));
click(byText('Hold for it again'),'unignore');ok('B4 Hold for it again restores the block',!!q('[data-appid=stalled]'));
jump('holddesk');ok('B4 Desktop-only hold: no buttons',!byText('Carry on without it')&&has('Decide it in Hermes Desktop'));
jump('holding');click(byText('Or ask Hermes to retry it…'),'retry');ok('B4 retry asks first',!!q('[data-appid=retry-confirm]'));click(byText('Ask Hermes to retry'),'retryyes');ok('B4 retry clears the hold with the app’s message',!A_().pending.length&&has('Retry requested'));

/* B5. remove: consequences from RemoveForm */
jump('remove');
const lis=[...document.querySelectorAll('#app [data-appid=remove-consequences] li')].map(l=>l.textContent);
ok('B5 consequences: 4 standard + armed + running cards = 6',lis.length===6&&lis.some(x=>x.includes('currently armed'))&&lis.some(x=>x.includes('still running'))&&lis.some(x=>x.includes('will no longer wake any room'))&&lis.some(x=>x.includes('can never be created again')),);
ok('B5 members · messages · id line, no confirm button until typed',has('4 members · 9 messages · hosted:a')&&!q('[data-appid=remove-confirm]'));
typeIn(q('#rm-typed'),'Release');ok('B5 partial name keeps it hidden',!q('[data-appid=remove-confirm]'));
typeIn(q('#rm-typed'),'Release council');ok('B5 exact name shows it',!!q('[data-appid=remove-confirm]'));
fire('nextRemoveFails');click(q('[data-appid=remove-confirm]'));ok('B5 busy shows Removing…',has('Removing…'));
await sleep(500);ok('B5 failure shows inline error and keeps the room',!!q('[data-appid=remove-error]')&&S.rooms.some(r=>r.id==='hosted:a'));
click(q('[data-appid=remove-confirm]'));await sleep(500);
ok('B5 success: room gone, notice on the idle screen',!S.rooms.some(r=>r.id==='hosted:a')&&has('Removed “Release council”. Hermes no longer lists it.'));

/* B6. new-room form rules */
jump('newform');
ok('B6 starts with zero members; first hint is the app’s',!q('[data-appid=rf-create]')&&has('Give the room a name.'));
typeIn(q('#f-name'),'Hotfix room');ok('B6 hint now asks for a member',has('Add at least one member.'));
click(q('[data-appid=rf-add]'));ok('B6 Add member adds a row with profile + handle + display name',document.querySelectorAll('#app .rf-member').length===1&&!!q('.rf-display'));
typeIn(q('[data-appid=rf-boardslug]'),'default');ok('B6 board slug clash with existing board is refused with the app’s message',has('already exists'));
typeIn(q('[data-appid=rf-boardslug]'),'parliament-docs-sweep-archived');ok('B6 archived board names clash too',has('already exists'));
typeIn(q('[data-appid=rf-boardslug]'),'parliament-hotfix-room');
const sel0=q('.rf-profile');sel0.value='forge';sel0.dispatchEvent(new Event('change',{bubbles:true}));
ok('B6 choosing a profile fills handle and display name',q('.rf-handle').value==='forge'&&q('.rf-display').value==='Forge'&&!!q('[data-appid=rf-create]'));
click(q('[data-appid=rf-add]'));const s1=document.querySelectorAll('#app .rf-profile')[1];s1.value='scout';s1.dispatchEvent(new Event('change',{bubbles:true}));
typeIn(document.querySelectorAll('#app .rf-handle')[1],'FORGE');ok('B6 duplicate handle (case-insensitive) is explained',has('already used by another member'));
typeIn(document.querySelectorAll('#app .rf-handle')[1],'scout');
fire('nextCreateFails');click(q('[data-appid=rf-create]'));ok('B6 Create shows Creating…',has('Creating…'));
await sleep(500);ok('B6 server error is shown next to Create and the form stays',!!q('[data-appid=rf-error]')&&!!q('[data-appid=roomform]'));
click(q('[data-appid=rf-create]'));await sleep(500);
ok('B6 retry creates the room, selects it, closes the form, notice names the board and that sending is OFF',S.sel==='hosted:pp-hotfix-room'&&!S.form&&has('Kanban board “parliament-hotfix-room”')&&has('sending is OFF'));
ok('B6 new room: posting off, unarmed; Arm in Observer',room().sends===false&&!room().armed);
jump('importform');ok('B6 import form carries members and the app’s notes',document.querySelectorAll('#app .rf-member').length===3&&has('Chat history is not copied')&&has('separate room')&&has('choose one'));

/* B7. status order follows the app’s status_line */
jump('holding');A_().asks=ASKS();render();ok('B7 holding outranks open questions in the sentence',has('stalled turn')&&!has('are waiting for you.'));
jump('trouble');ok('B7 members failing + armed → On hold sentence',has('On hold.')&&has('Forge'));
jump('trouble');A_().armed=false;A_().disarm='user';render();ok('B7 trouble while NOT armed is not an On-hold state (card still shown)',!has('On hold.')&&!!q('[data-appid=member-trouble]'));
jump('troubleblip');ok('B7 not-held trouble shows the card without Resume',!!q('[data-appid=member-trouble]')&&!q('[data-act=resume]'));

/* B8. engine banner: text from the backend, visible inside a room, even on a phone */
jump('engine');
ok('B8 banner shows the backend text above the app columns',!!q('[data-appid=engine-banner]')&&has('restarting'));
const bb=q('[data-appid=engine-banner]').getBoundingClientRect(),colsR=q('.cols').getBoundingClientRect();
ok('B8 banner is visible in the room view (above the columns, non-zero size)',bb.height>10&&bb.bottom<=colsR.top+1);
ok('B8 while the banner is up: composer, answer buttons, Ask the Chair, Check now are not drawn',!q('#draft')&&!byText('Ask the Chair for an update…'));
fire('hermesUp');ok('B8 banner clears',!q('[data-appid=engine-banner]'));

/* C. restored information */
jump('nosummary');toSummary();ok('C rule-based list when the Chair has not written a summary',!!q('[data-appid=briefing-rules]')&&has('latest decision'));
jump('guessed');toSummary();ok('C Chair line says "guessed" when inferred',has('guessed from who issues'));
jump('working');toSummary();ok('C verdict line has kind, detail, who and a Show link',has('go ahead with the signed build')&&!!q('[data-appid=verdictline] [data-act=show]'));
ok('C earlier summaries drawer',!!q('[data-appid=briefing-older]'));
jump('needs');ok('C ask chips: reminded / marked as a question / from the Chair’s summary; tagged-you line',has('reminded 1×')&&has('marked as a question')&&!!q('[data-appid=from-briefing]')&&has('Also tagged you 2×'));
toChat();ok('C transcript: asks-you chip, tags-you chip, full dd-mm-yyyy time',has('asks you')&&has('tags you')&&has('03-11-2026 15:22'));
ok('C markdown styles render: list, code block, quote, table, link, strikethrough',!!q('.prose ul')&&!!q('.prose pre code')&&!!q('.prose blockquote')&&!!q('.prose table')&&!!q('.prose a')&&!!q('.prose del'));
S.page='room';S.chat=false;render();
jump('stale');toSummary();ok('C stale summary chip + waiting line with time',!!q('[data-appid=briefing-stale]')&&has('waiting for the answer'));
jump('overdue');toSummary();ok('C overdue line',!!q('[data-appid=briefing-overdue]'));
jump('noChair');toSummary();ok('C no Chair known → one-line reason replaces Ask the Chair',!!q('[data-appid=briefing-why]')&&!byText('Ask the Chair for an update…'));
jump('postingoff');ok('C posting off → no "why" line (the tag already says it)',!q('[data-appid=briefing-why]')&&!!q('.tag.posting'));

/* D. core flows */
jump('working');fire('councilAsks');
ok('D event → Needs you block, header button gone, rail row hot',!!q('[data-appid=needs-you]')&&!q('.hact')&&(()=>{S.sel=null;render();const x=!!q('.room.hot');S.sel='hosted:a';render();return x})());
fire('revokeSends');ok('D posting revoked → answer buttons and composer vanish, Dismiss stays',!byText('Reply')&&!byText('Wait')&&!q('#draft')&&!!byText('Dismiss'));
fire('allowSends');click(byText('Wait'),'Wait');ok('D option shows the exact text first',!!q('[data-appid=confirm-text]')&&has('will be posted'));
click(q('[data-appid=confirm-send]'));ok('D confirm sends; ask removed; notice Sent.',A_().asks.length===1&&has('Sent.'));
click(q('[data-act=dismiss]'),'dismiss');ok('D no asks → calm: header button back',!!byText('Pause observer'));
fire('memberFails');ok('D trouble held: Resume rounds, no header button',!!byText('Resume rounds — I have fixed it')&&!q('.hact'));
click(byText('Resume rounds — I have fixed it'));ok('D resumed → Pause is back',!!byText('Pause observer'));
fire('memberOk');fire('cardStuck');click(byText('Carry on without it'),'release');ok('D stuck: release → "Wait for it again" + message',!!byText('Wait for it again')&&has('The card was not touched'));
fire('cardFree');
toSummary();click(byText('Ask the Chair for an update…'),'ask');click(q('[data-appid=briefing-yes]'));ok('D ask the Chair: waiting line + app message, link gone',has('waiting for the answer')&&has('usually within a minute or two')&&!byText('Ask the Chair for an update…'));
click(q('[data-act=page][data-id=observer]'));ok('D observer controls valid for armed room',!!byText('Pause observer')&&!!byText('Check now')&&!byText('Arm observer'));
click(byText('Pause observer'));ok('D paused → Arm again, Pause gone, headline says disarmed by you',!!byText('Arm again')&&!byText('Pause observer')&&has('continuation disarmed by you'));
click(byText('Arm again'));ok('D arm sheet has real boards (no archived), "(no Chair …)" and "(no board …)" options',!!q('[data-appid=chair]')&&q('[data-appid=chair]').textContent.includes('no Chair')&&q('[data-appid=board]').textContent.includes('no board')&&!q('[data-appid=board]').textContent.includes('archived'));
click(byText('Arm on latest request'));ok('D re-armed',room().armed);
click(byText('Stop discussion (native)'),'stop');ok('D Stop: app’s message, observer disarmed (Stopped)',has('Native Stop requested')&&!room().armed&&room().disarm==='stop');
jump('observer');typeIn(q('[data-appid=adopt-id]'),'nonsense');ok('D Track appears once something is typed',!!q('[data-appid=adopt]'));click(q('[data-appid=adopt]'));ok('D non-card id explained, not sent',has('is not a card id'));
typeIn(q('[data-appid=adopt-id]'),'t_deadbeef');click(q('[data-appid=adopt]'));ok('D unknown card id says not found',has('was not found on this goal'));
jump('mirror');ok('D mirror: Import only; transcript only; no composer/observer row/filters',!!q('[data-appid=import-room]')&&!q('#draft')&&!q('[data-act=page][data-id=observer]')&&!q('.fchip'));
click(q('[data-appid=import-room]'));ok('D import opens the form',S.form&&S.form.mode==='import');
jump('transcript');ok('D transcript: new marker; mark read clears',!!q('[data-appid=newmark]'));click(q('[data-appid=mark-read]'));ok('D unread cleared',A_().unread===0&&!q('[data-appid=newmark]'));
jump('catalogLoading');ok('D starting: one message, no actions',!q('.room')&&!q('.btn')&&has('Starting'));
jump('failed');ok('D cannot reach: shows the error text, no rooms',!q('.room')&&has('connection refused'));
jump('norooms');ok('D no rooms: one New room button',!!byText('New room'));

/* E. layout: tap targets (incl. <select>) and overflow in every key state */
const small=[],over=[];
for(const name of ['home','working','needs','trouble','holding','stuck','rounds','mirror','transcript','observer','observerbusy','newform','importform','formclash','arm','remove','nosummary','engine']){
  jump(name);
  document.querySelectorAll('#app .btn,#app .ib,#app .icap,#app .tile,#app .addrow,#app .navrow,#app .room,#app .back,#app .switch,#app .linkbtn,#app select,#app input[type=text],#app summary').forEach(e=>{
    const r=e.getBoundingClientRect();if(r.width===0||r.height===0)return;
    if(r.height<43.5) small.push(name+':'+(e.textContent||e.id||e.tagName).trim().slice(0,20)+' '+Math.round(r.height)+'px');
  });
  document.querySelectorAll('#app .scroll').forEach(e=>{if(e.scrollWidth>e.clientWidth+1)over.push(name+' '+e.scrollWidth+'>'+e.clientWidth)});
}
ok('E every tap target >= 44px incl. selects (engine-native rendering) '+JSON.stringify(small.slice(0,6)),small.length===0);
ok('E no horizontal overflow '+JSON.stringify(over),over.length===0);

/* F. registry == DOM for every registered element, every named state, every page it can be on */
const bad=[];let checks=0;
for(const name of Object.keys(JUMP)){
  jump(name);
  const pages=(S.form||!room()||room().kind==='mirror'||room().pane!=='ready')?[null]:SCREENS;
  for(const pg of pages){
    if(pg){S.page=pg[0];S.chat=pg[1];render()}
    const view=document.querySelector('#app .cols').dataset.view;if(view==='conn')continue;
    const c=ctx();
    for(const x of Object.values(REG)){
      if(!x.sel||!x.pages.includes(c.page))continue;
      checks++;
      const v=!!x.f(c),has=!!document.querySelector('#app '+x.sel);
      if(v!==has)bad.push(name+'/'+c.page+':'+x.id+' reg='+v+' dom='+has);
    }
  }
}
ok('F registry matches DOM: '+checks+' checks over '+Object.keys(JUMP).length+' states '+JSON.stringify(bad.slice(0,8)),bad.length===0);

/* H. design rules of v6: the state is the colour; icons carry themselves (no outlines); no bottom bar, no show/hide toggles */
const bareBtn=[],bareSvg=[],outl=[],toggles=[],fixedBottom=[],twoPrimary=[];
const visTxt=b=>{const c=b.cloneNode(true);c.querySelectorAll('.sr,svg').forEach(x=>x.remove());return c.textContent.trim()};
const bw=e=>['Top','Right','Bottom','Left'].map(k=>parseFloat(getComputedStyle(e)['border'+k+'Width'])||0);
for(const name of Object.keys(JUMP)){
  jump(name);
  const pgs=(S.form||!room()||room().kind==='mirror'||room().pane!=='ready')?[null]:SCREENS;
  for(const pg of pgs){
    if(pg){S.page=pg[0];S.chat=pg[1];render()}
    document.querySelectorAll('#app button').forEach(b=>{if(!visTxt(b)&&!b.getAttribute('aria-label'))bareBtn.push(name+':'+b.className)});
    document.querySelectorAll('#app svg.ic:not([aria-hidden=true])').forEach(e=>bareSvg.push(name));
    // no element draws a rectangular outline: only dividers (a single side) are allowed on bars/buttons/inputs
    document.querySelectorAll('#app button,#app .ib,#app .btn,#app .room,#app .msg .tx,#app .strip,#app select,#app input,#app textarea,#app .askcard,#app .fitem').forEach(e=>{const b=bw(e);if(b.filter(x=>x>0).length>=3)outl.push(name+':'+e.className)});
    // nothing collapses or expands: no aria-expanded, no <details>/<summary>, no show-more/less controls
    if(document.querySelector('#app [aria-expanded],#app details,#app summary,#app [data-act=expand],#app [data-act=toggle]'))toggles.push(name);
    // no bottom navigation: the only thing allowed to sit at the bottom edge of a screen is the composer
    document.querySelectorAll('#app *').forEach(e=>{const p=getComputedStyle(e).position;if((p==='fixed'||p==='sticky')&&e.closest('#app'))fixedBottom.push(name+':'+e.className)});
    // one filled primary per field item at most
    document.querySelectorAll('#app .fitem').forEach(f=>{if(f.querySelectorAll(':scope .btn.pri:not(.opt)').length>1)twoPrimary.push(name)});
  }
}
ok('H every icon-only button has an accessible name '+JSON.stringify(bareBtn.slice(0,5)),bareBtn.length===0);
ok('H every decorative icon is aria-hidden '+JSON.stringify(bareSvg.slice(0,3)),bareSvg.length===0);
ok('H no element draws a rectangular outline '+JSON.stringify(outl.slice(0,5)),outl.length===0);
ok('H no show/hide or expand/collapse control anywhere '+JSON.stringify(toggles.slice(0,5)),toggles.length===0);
ok('H no fixed/sticky bar (no bottom bar) '+JSON.stringify(fixedBottom.slice(0,5)),fixedBottom.length===0);
ok('H at most one primary action per field item '+JSON.stringify(twoPrimary.slice(0,3)),twoPrimary.length===0);
{ // the state is the colour
  const bg=sel=>getComputedStyle(document.querySelector('#app '+sel)).backgroundColor;
  jump('needs');ok('H needs-you: the whole screen is the accent field',bg('.fitem')!==getComputedStyle(document.querySelector('#app')).backgroundColor);
  const needsBg=bg('.fitem');jump('trouble');const troubleBg=bg('.fitem');
  ok('H a problem has a different colour from a question',needsBg!==troubleBg);
  jump('working');S.page='room';S.chat=true;render();ok('H calm room is a conversation: messages + composer, no field',!q('.fitem')&&!!q('.msgs')&&!!q('#draft'));
  jump('needs');ok('H needs-you shows the question once in giant type, answers as bars',!!q('.fitem .q')&&q('.fitem .q').getBoundingClientRect().height>0&&document.querySelectorAll('#app .fitem .opt').length===(A_().asks[0].options.length));
  toChat();ok('H the same question is the last message of the conversation, with its answers',!!q('.msgs .askcard')&&!!q('.msgs .askcard .opt'));
  const sizes=new Set();jump('working');toChat();document.querySelectorAll('#app *').forEach(e=>{if(e.children.length===0&&e.textContent.trim()&&getComputedStyle(e).fontFamily.includes('Courier'))sizes.add(Math.round(parseFloat(getComputedStyle(e).fontSize)))});
  ok('H one typeface, few sizes: '+[...sizes].sort((a,b)=>a-b).join(','),sizes.size<=6);
  jump('needs');S.sel=null;render();const rooms=[...document.querySelectorAll('#app .room')];
  ok('H room list: one band per room, hot rooms carry a number',rooms.length===S.rooms.length&&!!q('.room.hot .n'));
}
{ // a question or a problem owns the action: even in the chat view the header offers no Arm/Pause/Import
  const bad2=[];for(const nm of ['needs','trouble','holding','stuck','rounds']){jump(nm);toChat();if(q('.hact'))bad2.push(nm)}
  ok('H chat view of a room with a question/problem: no header action '+JSON.stringify(bad2),bad2.length===0);
  jump('working');toChat();ok('H calm room: exactly one header action (Pause)',document.querySelectorAll('#app .hact').length===1&&!!byText('Pause observer'));
}
{ // v7-1: content is divided by filled blocks + graphics, never by text alignment alone
  const fill=e=>{const c=getComputedStyle(e).backgroundColor;return c!=='rgba(0, 0, 0, 0)'&&c!=='transparent'};
  jump('working');toSummary();
  const bl=[...document.querySelectorAll('#app .page .blk')];
  ok('H7 summary: every statement is a filled block with its own icon ('+bl.length+' blocks)',bl.length>=6&&bl.every(b=>fill(b)&&!!b.querySelector('.cell svg')));
  ok('H7 summary: the Chair’s words are a filled block with a bar (like a Chair message), not loose text',!!q('.say')&&fill(q('.say')));
  for(const th of ['dark','light']){S.theme=th;render();
    const cells=[...document.querySelectorAll('#app [data-appid=briefing-points] .blk .cell')].map(e=>getComputedStyle(e).backgroundColor);
    ok('H7 summary ('+th+'): decided / in progress / open are told apart by tone and icon, not by position',cells.length===3&&new Set(cells).size===3);
  }S.theme='dark';render();
  const tiles=[...document.querySelectorAll('#app .tile')];
  ok('H7 summary: rounds and cards are drawn as segment meters in tiles',tiles.length===2&&tiles.every(t=>fill(t)&&!!t.querySelector('.segs,.tr')));
  const bord=[...document.querySelectorAll('#app .page *')].filter(e=>bw(e).some(x=>x>0)).map(e=>e.className);
  ok('H7 summary: no divider rules at all, only fills '+JSON.stringify(bord.slice(0,3)),bord.length===0);
  ok('H7 summary: no key/value text table left',!q('.page .kv')&&!q('.page .rule'));
  jump('nosummary');toSummary();ok('H7 summary without a Chair summary: each rule is a block with an icon',document.querySelectorAll('#app [data-appid=briefing-rules] .blk').length>=4);
  jump('working');S.page='observer';render();
  ok('H7 observer: state, posting, details are blocks with icons; no key/value text table',document.querySelectorAll('#app .page .blk').length>=5&&!q('.page .kv'));
  ok('H7 observer: list rows (cards, history) are filled',[...document.querySelectorAll('#app .drow')].every(fill));
}
{ // v7-2: the answer actions — one grid on every size
  const near=(a,b,t=1.5)=>Math.abs(a-b)<=t;
  for(const where of ['field','chat']){
    jump('needs');if(where==='chat')toChat();
    const host=q(where==='field'?'.fitem.ask':'.askcard'),ic3=host.querySelector('.ic3'),tiles=[...ic3.querySelectorAll('.icap')],opts=[...host.querySelectorAll('.opt')];
    const r=tiles.map(t=>t.getBoundingClientRect()),g=ic3.getBoundingClientRect(),o=opts[0].getBoundingClientRect();
    ok('H7 '+where+': Reply / Dismiss / Show message are 3 equal tiles in one row',tiles.length===3&&near(r[0].width,r[1].width)&&near(r[1].width,r[2].width)&&near(r[0].top,r[2].top));
    ok('H7 '+where+': the 3 tiles fill the full width of the answer column (= the option bars)',near(r[0].left,g.left)&&near(r[2].right,g.right)&&near(g.width,o.width));
    ok('H7 '+where+': options are full-width bars with an arrow',opts.length>=2&&opts.every(b=>near(b.getBoundingClientRect().width,g.width)&&!!b.querySelector('svg')));
    if(!WIDE){
      const sc=host.closest('.scroll,.msgs').getBoundingClientRect();
      ok('H7 '+where+' (phone): the answer column spans the screen width (edge to edge minus the page margin)',g.width>=sc.width-2*34);
    } else {
      const qs=host.querySelector('.qside').getBoundingClientRect(),as=host.querySelector('.aside').getBoundingClientRect();
      ok('H7 '+where+' (desktop): two columns — question left, answer column right, side by side',as.left>=qs.right+24&&as.width>=300&&as.width<=470);
    }
  }
}
{ // how much of the screen is words vs graphics (informational)
  const stat={};for(const [nm,pg,ch] of [['needs','room',false],['working','room',true],['working','observer',false],['working','summary',false]]){jump(nm);S.page=pg;S.chat=ch;render();stat[nm+'/'+pg]={words:(document.querySelector('#app').innerText.match(/\S+/g)||[]).length,icons:document.querySelectorAll('#app svg.ic').length}}
  R.push('METRIC '+JSON.stringify(stat));
}

/* G. coverage collection: every named state, every page, plus the mid-flow states */
for(const name of Object.keys(JUMP)){
  jump(name);collect();
  if(S.sel&&room()&&room().kind==='hosted'&&room().pane==='ready'&&!S.form){for(const pg of SCREENS){S.page=pg[0];S.chat=pg[1];render();collect()}}
}
jump('stuck');click(byText('Carry on without it'));collect();
jump('holding');A_().msgs.length;S.msg.stalled='x';render();collect();
jump('observer');typeIn(q('[data-appid=adopt-id]'),'t_1');collect();
jump('working');S.msg.briefing='x';toSummary();collect();
jump('arm');collect();
jump('working');typeIn(q('#draft'),'hi');collect();
jump('transcript');collect();
R.push('COVERAGE '+JSON.stringify({appids:[...seenIds],selectors:[...seenSel]}));
}catch(e){R.push('EXCEPTION '+e.message+' @ '+(e.stack||'').split('\n')[1])}
ok('no JS errors '+JSON.stringify(window.__errs),window.__errs.length===0);
return R.join('\n');
})()

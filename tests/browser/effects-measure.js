// turts-test-role: instrument
const { silentEnv, SILENT_ARGS } = require("./harness/silent-chrome.js");
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),{spawn,spawnSync}=require('node:child_process'),net=require('node:net');
const {chromium}=require('playwright-core');
const [prepared,fixtures,out]=process.argv.slice(2);if(!out)throw Error('Usage: node tests/browser/effects-measure.js PREPARED FIXTURES OUTPUT');fs.mkdirSync(out,{recursive:true});
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const zoom=process.env.TURTS_EFFECT_ZOOM||'normal';if(!['normal','near','far'].includes(zoom))throw Error('TURTS_EFFECT_ZOOM must be normal, near, or far');
const visibilityMode=process.env.TURTS_VISIBILITY_MODE;if(visibilityMode&&!['fog','allvisible'].includes(visibilityMode))throw Error('TURTS_VISIBILITY_MODE must be fog or allvisible');
// The eye is the intersection of clip x=0, y=0, w=0 planes. This records actual camera height.
function cameraHeight(scene){
 const m=scene.clip_from_world,a=[0,1,3].map(r=>[m[r],m[4+r],m[8+r],-m[12+r]]);
 for(let column=0;column<3;column++){
  let pivot=column;for(let row=column+1;row<3;row++)if(Math.abs(a[row][column])>Math.abs(a[pivot][column]))pivot=row;
  [a[column],a[pivot]]=[a[pivot],a[column]];const scale=a[column][column];if(Math.abs(scale)<1e-10)throw Error('singular camera matrix');
  for(let j=column;j<4;j++)a[column][j]/=scale;
  for(let row=0;row<3;row++)if(row!==column){const factor=a[row][column];for(let j=column;j<4;j++)a[row][j]-=factor*a[column][j]}
 }
 return a[1][3];
}
function sharedDrawCosts(scene,fixture){
 const assets=fs.readFileSync(fixture+'/assets/assets.ron','utf8'),costs={};
 for(const match of assets.matchAll(/\(id:\s*"([^"]+)",\s*path:\s*"([^"]+\.glb)"\)/g)){
  const bytes=fs.readFileSync(fixture+'/'+match[2]),length=bytes.readUInt32LE(12);
  if(bytes.readUInt32LE(0)!==0x46546c67||bytes.readUInt32LE(16)!==0x4e4f534a)throw Error('invalid GLB for skin guard');
  const gltf=JSON.parse(bytes.subarray(20,20+length).toString('utf8'));
  costs[match[1]]=new Set(gltf.meshes.flatMap(mesh=>mesh.primitives.map(primitive=>primitive.material))).size;
 }
 const actors={};
 for(const model of scene.models){
  if(model.unit_id==null)continue;
  const cost=costs[model.asset.split(':').pop()];
  if(!cost||model.quality!=='high'||model.level!==0||!model.ready)throw Error('SV7 changed detailed High model quality');
  actors[model.unit_id]=cost;
 }
 const expected=Object.values(actors).reduce((sum,cost)=>sum+cost,0);
 if(Object.keys(actors).length!==400||scene.shared_skins.shared_draws!==expected||scene.shared_skins.ordinary_draws!==0)throw Error('normal-view shared draws do not match accepted asset material groups');
 return actors;
}
function beginPan(page){
 let stopped=false,failure;
 const done=(async()=>{while(!stopped)for(const key of ['ArrowRight','ArrowLeft']){if(stopped)break;await page.keyboard.down(key);try{await sleep(180)}finally{await page.keyboard.up(key)}}})().catch(error=>{failure=error});
 return async()=>{stopped=true;await done;if(failure)throw failure};
}
const port=()=>new Promise(r=>{const s=net.createServer();s.listen(0,'127.0.0.1',()=>{const n=s.address().port;s.close(()=>r(n));});});
(async()=>{const result={status:'RUNNING',machine:{hostname:os.hostname(),cpu:os.cpus()[0].model,ram:os.totalmem(),os:os.release()},rows:[]};let context,server,profile;const save=()=>fs.writeFileSync(out+'/result.json',JSON.stringify(result,null,2));try{
for(const quality of ['high','low'].filter(q=>!process.env.TURTS_EFFECT_QUALITY||q===process.env.TURTS_EFFECT_QUALITY)) for(const [name,count]of [['battle200',200],['burning200',210],['battle400',400],['battle800',800],...(process.env.TURTS_EFFECT_SCENE==='battle2000'?[['battle2000',2000]]:[])].filter(([n])=>!process.env.TURTS_EFFECT_SCENE||n===process.env.TURTS_EFFECT_SCENE)){
profile=fs.mkdtempSync('/tmp/turts-effects-measure-');context=await chromium.launchPersistentContext(profile,{executablePath:'/usr/bin/google-chrome',headless:false, env: silentEnv(profile),viewport:{width:1280,height:720},ignoreDefaultArgs:['--enable-unsafe-swiftshader'],args:['--enable-gpu',...SILENT_ARGS, '--enable-unsafe-webgpu','--enable-features=Vulkan','--use-angle=vulkan','--disable-vulkan-surface','--no-first-run','--no-default-browser-check']});const controls={quality,...(process.env.TURTS_EFFECT_FLASHES==='off'?{damage_flashes:false}:{})};await context.addInitScript(controls=>localStorage.setItem('turts.v1.settings',JSON.stringify({controls})),controls);const page=context.pages()[0],errors=[];page.on('pageerror',e=>errors.push(String(e)));const browserSession=await context.browser().newBrowserCDPSession();result.browser=await browserSession.send('Browser.getVersion');
const pack=spawnSync(prepared+'/bin/turts-pack',[fixtures+'/'+name],{encoding:'utf8'});fs.writeFileSync(out+'/'+name+'-pack.log',pack.stdout+pack.stderr);if(pack.status!==0)throw Error('pack '+name+': '+pack.stderr);
const http=await port(),ws=await port(),url=`http://127.0.0.1:${http}`,config=out+'/'+name+'-server.ron';fs.writeFileSync(config,`(game_package:"${fixtures}/${name}.tar",http_listen:"127.0.0.1:${http}",ws_listen:"127.0.0.1:${ws}",public_url:"${url}",tick_hz:20,static_dir:"${prepared}/dist")`);const fd=fs.openSync(out+'/'+name+'-server.log','w');server=spawn(prepared+'/bin/turts_server',[config,'--command-script',fixtures+'/'+name+'-commands.json'],{stdio:['ignore',fd,fd],env:{...process.env,TURTS_COMPUTER_SLOT:''}});fs.closeSync(fd);
for(let i=0;i<200;i++){try{if((await fetch(url+'/advertisement.json')).ok)break;}catch{}if(server.exitCode!=null)throw Error('server stopped '+name);await sleep(100);}
await page.goto(url+'/?server='+encodeURIComponent(url)+'&ws='+encodeURIComponent(`ws://127.0.0.1:${ws}`)+(process.env.TURTS_SKIN_REFERENCE==='1'?'&skin_reference=1':'')+(process.env.TURTS_SKIN_MATRIX_LIMIT!==undefined?'&skin_matrix_limit='+encodeURIComponent(process.env.TURTS_SKIN_MATRIX_LIMIT):''));const read=()=>page.evaluate(()=>{if(typeof turts_scene!=='function')return null;const v=turts_scene();return v?JSON.parse(v):null});
let scene;const end=Date.now()+90000;while(Date.now()<end){scene=await read();if(scene?.units?.length===count&&scene.models?.every(m=>m.ready)&&scene.animations?.length===(name==='burning200'?200:count))break;if(errors.length)throw Error(errors.join('\n'));await sleep(50);}if(scene?.animations?.length!==(name==='burning200'?200:count))throw Error('models not ready '+name);
await page.mouse.click(640,360);const adapter=await page.evaluate(async()=>{const a=await navigator.gpu.requestAdapter();return {...a.info.toJSON?.(),description:a.info.description,isFallbackAdapter:a.info.isFallbackAdapter};});if(adapter.isFallbackAdapter)throw Error('software GPU');
// Warm the real shooting and particle paths before the timing window.
await page.evaluate(name=>new Promise((resolve,reject)=>{const end=performance.now()+60000;function frame(){const s=JSON.parse(turts_scene());const buildingsReady=name!=='burning200'||(s.units.length===210&&Array.from({length:10},(_,i)=>s.effects?.combat?.health?.[String(201+i)]).every(h=>h>0&&h<1000000));if(buildingsReady&&s.effects?.pool?.active>0&&s.animations.filter(a=>(/2H_Ranged|1H_Melee/.test(a.clip||''))).length>=200)return resolve();if(performance.now()>end)return reject(Error('no sustained shooting'));requestAnimationFrame(frame);}frame();}),name);await sleep(5000);
const beforeZoom=await read();
if(visibilityMode&&beforeZoom.animations.filter(a=>a.visible&&!a.dead).length!==count)throw Error('SV7 normal view did not show all400 actors before zoom');
const actorDrawCosts=visibilityMode?sharedDrawCosts(beforeZoom,fixtures+'/'+name):null;
if(zoom!=='normal'){
 await page.mouse.move(640,360);
 for(let i=0;i<4;i++){await page.mouse.wheel(0,zoom==='near'?-10000:10000);await sleep(100)}
 await sleep(2000);
}
const visibility=visibilityMode?await page.evaluate(async()=>{const d=JSON.parse(await turts_debug_request()),k=d.knowledge;return{units:d.replicated_world.units.length,knowledge:k?{basis:k.basis,cells:k.grid.columns*k.grid.rows,observed:k.observed.reduce((n,byte)=>n+byte.toString(2).replaceAll('0','').length,0),explored:k.explored.reduce((n,byte)=>n+byte.toString(2).replaceAll('0','').length,0)}:null};}):null;
if(visibilityMode==='fog'&&(!visibility.knowledge||visibility.knowledge.observed>=visibility.knowledge.cells))throw Error('SV7 fog case lacks an enabled partially unobserved grid');
if(visibilityMode==='allvisible'&&visibility.knowledge!==null)throw Error('SV7 baseline unexpectedly carries fog');
if(visibilityMode&&visibility.units!==count)throw Error('SV7 changed the400-actor permitted workload');
const afterZoom=await read(),camera_height=cameraHeight(afterZoom);
if(visibilityMode&&zoom!=='normal'){const hud=fs.readFileSync(fixtures+'/'+name+'/interface/hud.ron','utf8'),field=zoom==='near'?'minimum':'maximum',bound=Number(hud.match(zoom==='near'?/minimum:\s*([0-9.]+)/:/maximum:\s*([0-9.]+)/)?.[1]);if(!Number.isFinite(bound)||Math.abs(camera_height-bound)>.05)throw Error('wheel input did not reach authored '+field+': '+camera_height+' vs '+bound);}
const environment=await page.evaluate(async()=>typeof turts_debug_request==='function'?JSON.parse(await turts_debug_request()).environment:null);
if(process.env.TURTS_ENVIRONMENT_CHECK==='1'){
 const camera=environment?.camera,g=environment?.ground?.[0];
 if(!camera||camera.samples!==1||camera.fxaa!==(quality!=='low')||Boolean(camera.fog)!==(quality!=='low')||!g||Math.abs(g.min[0]+64)>.01||Math.abs(g.min[2]+64)>.01)throw Error('environment features or fallback missing: '+JSON.stringify(environment));
}
await page.screenshot({path:out+'/'+name+'-'+quality+'.png'});
let cpuSession;if(process.env.TURTS_CPU_PROFILE==='1'){cpuSession=await context.newCDPSession(page);await cpuSession.send('Profiler.enable');await cpuSession.send('Profiler.setSamplingInterval',{interval:1000});await cpuSession.send('Profiler.start');}
const stopPan=process.env.TURTS_EFFECT_PAN==='1'?beginPan(page):async()=>{};let sample;
const pollEveryFrame=process.env.TURTS_EFFECT_SCENE_POLL==='frame';try{sample=await page.evaluate(({pollEveryFrame,actorDrawCosts})=>new Promise(resolve=>{let first,last,high=0;const frames=[],states=[];function f(now){const sampleDue=states.length===0||now-states[states.length-1].at>=500;const s=sampleDue||pollEveryFrame?JSON.parse(turts_scene()):null;high=Math.max(high,turts_memory_bytes());if(first===undefined)first=now;if(last!==undefined)frames.push(now-last);last=now;if(sampleDue)states.push({at:now,crowd:s.crowd_poses,shared_skins:s.shared_skins,draw_meshes:s.draw_meshes,changed_unit_roots:s.changed_unit_roots,changed_local_unit_roots:s.changed_local_unit_roots,visible:s.animations.filter(a=>a.visible&&!a.dead).length,expected_visible_shared_draws:actorDrawCosts?s.animations.filter(a=>a.visible&&!a.dead).reduce((n,a)=>n+actorDrawCosts[a.unit_id],0):null,expected_offscreen_ordinary_draws:actorDrawCosts?s.animations.filter(a=>!a.visible&&!a.dead).reduce((n,a)=>n+actorDrawCosts[a.unit_id],0):null,clip_from_world:s.clip_from_world,shooting:s.animations.filter(a=>(/2H_Ranged|1H_Melee/.test(a.clip||''))).length,melee:s.animations.filter(a=>a.clip?.includes('1H_Melee')).length,ranged:s.animations.filter(a=>a.clip?.includes('2H_Ranged')).length,effects:s.effects,bodies:s.body_count,units:s.units.length});if(now-first>=10000)return resolve({frames,states,wasm_high_water:high});requestAnimationFrame(f);}requestAnimationFrame(f);}),{pollEveryFrame,actorDrawCosts});}finally{await stopPan()}
if(cpuSession){const profile=await cpuSession.send('Profiler.stop');fs.writeFileSync(out+'/'+name+'-'+quality+'.cpuprofile',JSON.stringify(profile.profile));await cpuSession.detach();}
const sorted=[...sample.frames].sort((a,b)=>a-b),pct=p=>sorted[Math.floor((sorted.length-1)*p)];const fps=1000*sample.frames.length/sample.frames.reduce((a,b)=>a+b,0);const row={scene:name,quality,controls,zoom,camera_height,visibility,normal_view_visible:beforeZoom.animations.filter(a=>a.visible&&!a.dead).length,scene_sampling_interval_ms:pollEveryFrame?0:500,environment,panning:process.env.TURTS_EFFECT_PAN==='1',units:count,fps,p50_ms:pct(.5),p95_ms:pct(.95),wasm_high_water_bytes:sample.wasm_high_water,adapter,states:sample.states,frames_ms:sample.frames,errors};if(row.panning&&new Set(row.states.map(state=>JSON.stringify(state.clip_from_world))).size<2)throw Error('Arrow inputs did not pan the camera');result.rows.push(row);save();console.log(`${name} ${quality}: ${fps.toFixed(2)} FPS p95 ${row.p95_ms.toFixed(2)} ms`);
await context.close();context=null;fs.rmSync(profile,{recursive:true,force:true});server.kill('SIGTERM');await new Promise(r=>server.once('exit',r));server=null;
if(count===400&&quality==='high'&&fps<30){result.status='NEEDS_CHEAPER_EFFECTS_PATH';save();process.exitCode=3;return;}
if(name==='burning200'&&row.states.some(s=>s.units!==210||!Array.from({length:10},(_,i)=>s.effects?.combat?.health?.[String(201+i)]).every(h=>h>0&&h<1000000)))throw Error('burning fixture lost a building or failed to ignite all ten');
if(process.env.TURTS_EFFECT_MIXED==='1'){
 const first=row.states[0],last=row.states[row.states.length-1];
 const placements=fs.readFileSync(fixtures+'/'+name+'/maps/field.ron','utf8');
 const countKind=kind=>[...placements.matchAll(/unit:\s*"skirmish:([^"]+)"/g)].filter(match=>match[1]===kind).length;
 const expectedMix={melee:countKind('swordsman')+countKind('warrior'),ranged:countKind('soldier')};
 row.expected_mix=expectedMix;
 if(expectedMix.melee+expectedMix.ranged!==count||!expectedMix.melee||!expectedMix.ranged)throw Error('fixture lacks the expected mixed infantry');
 const ids=Object.keys(first.effects.combat.health);
 row.damaged_units=ids.filter(id=>last.effects.combat.health[id]<first.effects.combat.health[id]).length;
 save();
 if(row.states.some(s=>s.units!==count||(zoom==='normal'&&s.visible!==count))||ids.length!==count||row.damaged_units!==count||!row.states.some(s=>s.melee===expectedMix.melee&&s.ranged===expectedMix.ranged))throw Error('mixed combat stopped dealing damage or lost a visible actor');
}else if(row.states.some(s=>s.shooting<(name==='burning200'?200:count)*.95))throw Error('combat row stopped shooting '+name);
if(process.env.TURTS_SHARED_SKIN_CHECK==='1'&&row.states.some(s=>!s.shared_skins||!s.shared_skins.enabled||s.shared_skins.palettes<1||s.shared_skins.matrices>65536||
 (actorDrawCosts?(s.shared_skins.shared_draws!==s.expected_visible_shared_draws||s.shared_skins.ordinary_draws!==(zoom==='normal'?0:s.expected_offscreen_ordinary_draws)):(s.shared_skins.shared_draws<count*2||s.shared_skins.ordinary_draws!==0))))throw Error('onscreen shared skin coverage or bounded palette missing');
}if(!result.rows.length)throw Error('no benchmark scene selected');result.status='PASS';save();}catch(e){result.status='FAIL';result.error=String(e.stack||e);save();console.error(e);process.exitCode=1;}finally{if(context)await context.close();if(server){server.kill('SIGTERM');await new Promise(r=>server.once('exit',r));}if(profile)fs.rmSync(profile,{recursive:true,force:true});}})();

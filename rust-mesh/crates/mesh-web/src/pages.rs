//! Pages HTML (inline, sans framework, clair/sombre). Tout contenu dynamique est inséré côté client
//! via `textContent` (jamais `innerHTML`, hors SVG du QR produit par le serveur).

const CSS: &str = r#"
:root{color-scheme:light dark;--bg:#f6f7f9;--fg:#1c2128;--mut:#667085;--card:#fff;--bd:#d9dde3;--ac:#2563eb;--ok:#16a34a;--warn:#d97706;--bad:#dc2626}
@media(prefers-color-scheme:dark){:root{--bg:#0f1318;--fg:#e6e9ee;--mut:#98a2b3;--card:#171c23;--bd:#2a313b;--ac:#6ea0ff;--ok:#4ade80;--warn:#fbbf24;--bad:#f87171}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,sans-serif}
main{max-width:960px;margin:0 auto;padding:16px}h1{font-size:1.4rem;margin:.2em 0}h2{font-size:1.05rem;margin:0 0 .6em}
.card{background:var(--card);border:1px solid var(--bd);border-radius:10px;padding:14px;margin:12px 0;overflow-x:auto}
.mut{color:var(--mut)}table{border-collapse:collapse;width:100%}th,td{text-align:left;padding:5px 8px;border-bottom:1px solid var(--bd);white-space:nowrap}
code,.mono{font-family:ui-monospace,monospace;font-size:.88em;word-break:break-all;white-space:normal}
button,select,input{font:inherit;color:inherit;background:var(--card);border:1px solid var(--bd);border-radius:6px;padding:6px 10px}
button{cursor:pointer;background:var(--ac);color:#fff;border-color:var(--ac)}button.sec{background:var(--card);color:var(--fg);border-color:var(--bd)}
.ok{color:var(--ok)}.warn{color:var(--warn)}.bad{color:var(--bad)}.row{display:flex;gap:10px;flex-wrap:wrap;align-items:end}
.qr svg{width:240px;height:240px;background:#fff;border-radius:8px;padding:8px}svg text{fill:var(--fg);font-size:11px}
"#;

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\"><title>{title}</title><style>{CSS}</style></head><body><main>{body}</main></body></html>"
    )
}

pub fn status_page() -> String {
    page(
        "Statut du nœud",
        r##"<h1 id="t">Statut du nœud</h1><p class="mut" id="sub">chargement…</p>
<div class="card"><h2>Carte</h2><svg id="map" viewBox="0 0 600 340" width="100%" role="img" aria-label="Carte du mesh"></svg><div id="rel" style="margin-top:8px"></div><p class="mut" style="margin:4px 0 0">Cliquez un nœud pour voir ses liens. Trait fin : lien annoncé par un autre nœud.</p></div>
<div class="card" id="exc" style="display:none"><h2>Sorties Internet</h2><table><thead><tr><th></th><th>Nom</th><th>IP mesh</th><th>État</th><th>Chemin</th><th>RTT</th><th>Handshake</th><th>DNS</th></tr></thead><tbody id="exits"></tbody></table><p class="mut" id="exs" style="margin:6px 0 0"></p></div>
<div class="card"><h2>Pairs</h2><table><thead><tr><th>Nom</th><th>IP mesh</th><th>Endpoint</th><th>Chemin</th><th>RTT</th><th>Handshake</th><th>Reçu</th><th>Émis</th><th>Débit ↓</th><th>Débit ↑</th></tr></thead><tbody id="peers"></tbody></table></div>
<p class="mut"><a href="/api/status">JSON</a></p>
<script>
const $=id=>document.getElementById(id),prev={};
const fb=n=>{const u=['o','Ko','Mo','Go','To'];let i=0;while(n>=1024&&i<4){n/=1024;i++}return n.toFixed(i?1:0)+' '+u[i]};
const fr=n=>n==null?'—':fb(n)+'/s';
function td(tr,t,c){const d=document.createElement('td');d.textContent=t;if(c)d.className=c;tr.appendChild(d)}
function svg(n,a,p){const e=document.createElementNS('http://www.w3.org/2000/svg',n);for(const k in a)e.setAttribute(k,a[k]);if(p)p.appendChild(e);return e}
let last=null,sel=null;
function nodesOf(s){const m=new Map();m.set(s.node_id,{id:s.node_id,name:s.node_name,ip:s.mesh_ip,self:true});
for(const p of s.peers)m.set(p.node_id,{id:p.node_id,name:p.name,ip:p.mesh_ip,self:false,p});
for(const e of s.topology||[])for(const k of [e.a,e.b])if(!m.has(k))m.set(k,{id:k,name:k.slice(0,8),ip:null,self:false,far:true});
return [...m.values()]}
const col=e=>e.path=='lan'?'#16a34a':e.path=='internet'?'#2563eb':e.path=='relay'?'#d97706':'#98a2b3';
function draw(s){last=s;const m=$('map');m.replaceChildren();const ns=nodesOf(s);if(!sel||!ns.some(n=>n.id==sel))sel=s.node_id;
const cx=300,cy=165,n=ns.length;ns.forEach((o,i)=>{const a=2*Math.PI*i/Math.max(n,1)-Math.PI/2;o.x=cx+190*Math.cos(a);o.y=cy+120*Math.sin(a)});
const by=new Map(ns.map(o=>[o.id,o]));const es=s.topology||[];
const order=es.slice().sort((x,y)=>(x.a==sel||x.b==sel)-(y.a==sel||y.b==sel));
for(const e of order){const A=by.get(e.a),B=by.get(e.b);if(!A||!B)continue;const hl=e.a==sel||e.b==sel;
svg('line',{x1:A.x,y1:A.y,x2:B.x,y2:B.y,stroke:col(e),'stroke-width':hl?3:(e.source=='local'?1.6:1),'stroke-opacity':hl?1:.45},m)}
for(const o of ns){const live=o.self||(!(o.p&&o.p.offline)&&es.some(e=>(e.a==o.id||e.b==o.id)&&(e.a==s.node_id||e.b==s.node_id)));
const g=svg('g',{style:'cursor:pointer'},m);g.addEventListener('click',()=>{sel=o.id;draw(last)});
svg('circle',{cx:o.x,cy:o.y,r:o.self?13:10,fill:o.self?'#2563eb':live?'#16a34a':'#98a2b3',stroke:o.id==sel?'#f59e0b':'none','stroke-width':3},g);
const t=svg('text',{x:o.x,y:o.y+(o.y<cy?-18:26),'text-anchor':'middle'},g);t.textContent=o.name+(o.self?' (ce nœud)':'')+(o.p&&o.p.offline?' (hors ligne)':'')}
links(s,by)}
function links(s,by){const d=$('rel'),o=by.get(sel);d.replaceChildren();if(!o)return;
const h=document.createElement('strong');h.textContent=o.name+(o.ip?' ('+o.ip+')':'')+' — relié à :';d.appendChild(h);
const es=(s.topology||[]).filter(e=>e.a==sel||e.b==sel);
if(!es.length){const p=document.createElement('div');p.className='mut';p.textContent='aucun lien connu';d.appendChild(p);return}
const ul=document.createElement('ul');for(const e of es){const q=by.get(e.a==sel?e.b:e.a),li=document.createElement('li');
li.textContent=(q?q.name+(q.ip?' ('+q.ip+')':''):'?')+' · '+(e.path=='lan'?'LAN':e.path=='internet'?'Internet':e.path=='relay'?'Relais':'chemin inconnu')+(e.rtt_ms!=null?' · '+e.rtt_ms+' ms':'')+(e.source=='local'?'':' · annoncé par un pair');ul.appendChild(li)}d.appendChild(ul)}
async function tick(){try{const s=await(await fetch('/api/status',{cache:'no-store'})).json(),now=Date.now()/1000;
$('t').textContent='Nœud '+s.node_name+' — '+s.mesh_name;
$('sub').textContent='IP mesh '+(s.mesh_ip||'—')+' · port UDP '+s.listen_port+' · '+s.peers.filter(p=>!p.offline).length+' pair(s) joignable(s)'+(s.peers.some(p=>p.offline)?' · '+s.peers.filter(p=>p.offline).length+' hors ligne':'')+(s.cert_expires_at?' · certificat expire le '+new Date(s.cert_expires_at*1000).toLocaleDateString():'');
const tb=$('peers');tb.replaceChildren();
for(const p of s.peers){const o=prev[p.node_id];let dr=null,du=null;if(o&&now>o.t){dr=(p.rx_bytes-o.rx)/(now-o.t);du=(p.tx_bytes-o.tx)/(now-o.t);if(dr<0||du<0){dr=du=null}}
prev[p.node_id]={t:now,rx:p.rx_bytes,tx:p.tx_bytes};
const tr=document.createElement('tr');if(p.offline){tr.style.opacity='.5'}td(tr,p.offline?p.name+' (hors ligne)':p.name);td(tr,p.mesh_ip||'—','mono');td(tr,p.endpoint||'—','mono');td(tr,p.path=='lan'?'LAN':p.path=='internet'?'Internet':p.path=='relay'?'Relais':'—');
td(tr,p.rtt_ms!=null?p.rtt_ms+' ms':'—');td(tr,p.last_handshake_secs!=null?'il y a '+p.last_handshake_secs+' s':'—',p.last_handshake_secs!=null&&p.last_handshake_secs<180?'ok':'warn');
td(tr,fb(p.rx_bytes));td(tr,fb(p.tx_bytes));td(tr,fr(dr));td(tr,fr(du));tb.appendChild(tr)}
const ex=$('exits');ex.replaceChildren();const xs=s.exit_nodes||[];$('exc').style.display=xs.length||s.exit_offering||s.exit_selected?'':'none';
for(const x of xs){const tr=document.createElement('tr');if(!x.online)tr.style.opacity='.5';td(tr,x.selected?'●':'','ok');td(tr,x.name);td(tr,x.mesh_ip||'—','mono');td(tr,x.online?'en ligne':'hors ligne',x.online?'ok':'warn');
td(tr,x.path=='relay'?'Relais':x.path=='lan'||x.path=='internet'?'Direct':'—');td(tr,x.rtt_ms!=null?x.rtt_ms+' ms':'—');td(tr,x.last_handshake_secs!=null?'il y a '+x.last_handshake_secs+' s':'—');td(tr,x.dns||'—','mono');ex.appendChild(tr)}
$('exs').textContent=(s.exit_offering?'Ce nœud offre une sortie Internet. ':'')+(s.exit_selected?'Sortie choisie : '+((xs.find(x=>x.selected)||{}).name||'inconnue')+(s.exit_route_on?'':' (injoignable : trafic direct)')+(s.exit_kill_switch?' · kill switch':'')+'. ':'')+'Choix : mesh exit use <nom> (CLI) ou l\u2019application Android.';
draw(s)}catch(e){$('sub').textContent='statut indisponible'}}
tick();setInterval(tick,2000);
</script>"##,
    )
}

pub fn portal_home(mesh_name: &str) -> String {
    let body = r##"<h1>Rejoindre le mesh <span id="mn"></span></h1><p class="mut" id="who"></p>
<div class="card"><h2>Scanner avec l'application rust-mesh</h2><div class="row"><div class="qr" id="qr">…</div>
<div><p>Ce code est valable 10 minutes et à usage unique ; il se renouvelle automatiquement.</p><p class="mono" id="qurl"></p>
<p class="mut">Sur un poste : <code id="cmd"></code></p></div></div></div>
<div class="card"><h2>Créer un lien d'invitation</h2><div class="row">
<label>Durée<br><select id="ttl"><option value="900">15 minutes</option><option value="86400" selected>24 heures</option><option value="604800">7 jours</option></select></label>
<label>Usages<br><input id="uses" type="number" min="1" max="10" value="1" style="width:5em"></label>
<label>Note<br><input id="note" maxlength="80" placeholder="ex. téléphone de Léa"></label>
<label class="adm" style="display:none"><input id="inv" type="checkbox"> peut inviter</label>
<button id="mk">Créer un lien d'invitation</button></div><p id="msg" class="bad"></p></div>
<div class="card"><h2 id="lt">Mes liens actifs</h2><table><thead><tr><th>Lien</th><th>Note</th><th class="own">Propriétaire</th><th>Expire</th><th>Usages</th><th></th></tr></thead><tbody id="links"></tbody></table></div>
<script>
const $=id=>document.getElementById(id),H={'X-Requested-With':'mesh-portal','Content-Type':'application/json'};
function td(tr,t,c){const d=document.createElement('td');d.textContent=t;if(c)d.className=c;tr.appendChild(d);return d}
async function qr(){try{const r=await fetch('/api/qr',{cache:'no-store'});if(!r.ok)throw 0;const j=await r.json();$('qr').innerHTML=j.svg;$('qurl').textContent=j.url;$('cmd').textContent='mesh join '+j.url;
setTimeout(qr,Math.max(5,Math.min(60,j.expires_at-Date.now()/1000-150))*1000)}catch(e){setTimeout(qr,10000)}}
async function list(){const r=await fetch('/api/codes',{cache:'no-store'});if(!r.ok)return;const j=await r.json();
$('who').textContent='Connecté : '+j.user+(j.is_admin?' (administrateur)':'');$('mn').textContent=j.mesh_name;
$('lt').textContent=j.is_admin?'Tous les liens actifs':'Mes liens actifs';document.querySelectorAll('.adm').forEach(e=>e.style.display=j.is_admin?'':'none');document.querySelectorAll('.own').forEach(e=>e.style.display=j.is_admin?'':'none');
const tb=$('links');tb.replaceChildren();for(const c of j.codes){const tr=document.createElement('tr');
const a=td(tr,'');const l=document.createElement('a');l.href=c.url;l.textContent=c.url.length>48?c.url.slice(0,45)+'…':c.url;a.className='mono';a.appendChild(l);
const cp=document.createElement('button');cp.className='sec';cp.textContent='Copier';cp.onclick=()=>navigator.clipboard&&navigator.clipboard.writeText(c.url);a.appendChild(cp);
td(tr,c.note+(c.can_invite?' (peut inviter)':''));const o=td(tr,c.owner_name);o.className='own';o.style.display=j.is_admin?'':'none';
td(tr,new Date(c.expires_at*1000).toLocaleString());td(tr,c.uses_left+' / '+c.max_uses);
const b=td(tr,'');const rb=document.createElement('button');rb.className='sec';rb.textContent='Révoquer';rb.onclick=async()=>{await fetch('/api/codes/'+c.id+'/revoke',{method:'POST',headers:H,body:'{}'});list()};b.appendChild(rb);tb.appendChild(tr)}}
$('mk').onclick=async()=>{$('msg').textContent='';const r=await fetch('/api/codes',{method:'POST',headers:H,body:JSON.stringify({ttl_secs:+$('ttl').value,max_uses:+$('uses').value,note:$('note').value,can_invite:$('inv').checked})});
if(!r.ok){$('msg').textContent='Création impossible ('+r.status+')';return}$('note').value='';list()};
qr();list();setInterval(list,30000);
</script>"##;
    page(&format!("Rejoindre {mesh_name}"), body)
}

/// Page d'atterrissage de `/j/<code>` : identique quel que soit le code (aucune fuite d'information).
pub fn landing() -> String {
    page(
        "Rejoindre le mesh",
        r##"<h1>Rejoindre le mesh</h1>
<div class="card"><p><a id="open" href="#"><button>Ouvrir dans l'app rust-mesh</button></a></p>
<p class="mut">Si l'application est installée, ce lien l'ouvre directement (Android). Sinon :</p>
<ul><li>Téléchargez l'application : <a href="https://gitea.nuc.mortier.live/admin/homelab-vpn/releases">releases</a></li>
<li>Sur un poste, exécutez : <code id="cmd">mesh join &lt;lien&gt;</code></li></ul></div>
<script>document.getElementById('open').href=location.href;document.getElementById('cmd').textContent='mesh join '+location.href;</script>"##,
    )
}

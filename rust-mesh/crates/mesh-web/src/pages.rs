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
<div class="card" id="dsc" style="display:none"><h2>DNS partagés</h2><table><thead><tr><th>Domaine</th><th>Nœud</th><th>Serveurs</th><th>Utilisation</th></tr></thead><tbody id="dsh"></tbody></table><p class="mut" id="dss" style="margin:6px 0 0"></p></div>
<div class="card"><h2>Pairs</h2><table><thead><tr><th>Nom</th><th>IP mesh</th><th>Endpoint</th><th>Chemin</th><th>RTT</th><th>Handshake</th><th>Reçu</th><th>Émis</th><th>Débit ↓</th><th>Débit ↑</th><th>Capacités</th></tr></thead><tbody id="peers"></tbody></table></div>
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
$('sub').textContent='IP mesh '+(s.mesh_ip||'—')+(s.mesh_ip6?' · IPv6 '+s.mesh_ip6:'')+' · port UDP '+s.listen_port+' · NAT '+({aucun:'aucun',independant:'indépendant',dependant:'dépendant (symétrique)'}[s.nat_type]||'inconnu')+((s.public_endpoints||[]).length?' · public '+s.public_endpoints.join(', '):'')+' · '+s.peers.filter(p=>!p.offline).length+' pair(s) joignable(s)'+(s.peers.some(p=>p.offline)?' · '+s.peers.filter(p=>p.offline).length+' hors ligne':'')+(s.cert_expires_at?' · certificat expire le '+new Date(s.cert_expires_at*1000).toLocaleDateString():'');
const tb=$('peers');tb.replaceChildren();
for(const p of s.peers){const o=prev[p.node_id];let dr=null,du=null;if(o&&now>o.t){dr=(p.rx_bytes-o.rx)/(now-o.t);du=(p.tx_bytes-o.tx)/(now-o.t);if(dr<0||du<0){dr=du=null}}
prev[p.node_id]={t:now,rx:p.rx_bytes,tx:p.tx_bytes};
const tr=document.createElement('tr');if(p.offline){tr.style.opacity='.5'}td(tr,(p.offline?p.name+' (hors ligne)':p.name)+(p.mesh?' · mesh voisin':''));td(tr,p.mesh_ip||'—','mono');td(tr,p.endpoint||'—','mono');td(tr,p.path=='lan'?'LAN':p.path=='internet'?'Internet':p.path=='relay'?'Relais':'—');
td(tr,p.rtt_ms!=null?p.rtt_ms+' ms':'—');td(tr,p.last_handshake_secs!=null?'il y a '+p.last_handshake_secs+' s':'—',p.last_handshake_secs!=null&&p.last_handshake_secs<180?'ok':'warn');
td(tr,fb(p.rx_bytes));td(tr,fb(p.tx_bytes));td(tr,fr(dr));td(tr,fr(du));td(tr,(p.capabilities||[]).map(c=>c==='ssh'?'ssh:'+(p.ssh_port||22):c==='screen'?'screen:'+(p.screen_proto||'vnc'):c).join(', ')||'—');tb.appendChild(tr)}
const ex=$('exits');ex.replaceChildren();const xs=s.exit_nodes||[];$('exc').style.display=xs.length||s.exit_offering||s.exit_selected?'':'none';
for(const x of xs){const tr=document.createElement('tr');if(!x.online)tr.style.opacity='.5';td(tr,x.elected?'●':x.selected?'○':'','ok');td(tr,x.name+(x.v6?' (IPv4+IPv6)':''));td(tr,x.mesh_ip||'—','mono');td(tr,x.online?'en ligne':'hors ligne',x.online?'ok':'warn');
td(tr,x.path=='relay'?'Relais':x.path=='lan'||x.path=='internet'?'Direct':'—');td(tr,x.rtt_ms!=null?x.rtt_ms+' ms':'—');td(tr,x.last_handshake_secs!=null?'il y a '+x.last_handshake_secs+' s':'—');td(tr,x.dns||'—','mono');ex.appendChild(tr)}
const ds=$('dsh');ds.replaceChildren();const dl=[...(s.dns_share_own||[]).map(r=>({domain:r.domain,node:s.node_name+' (ce nœud)',servers:r.servers,own:true})),...(s.dns_shared||[])];$('dsc').style.display=dl.length?'':'none';
for(const d of dl){const tr=document.createElement('tr');td(tr,d.domain,'mono');td(tr,d.node);td(tr,(d.servers||[]).join(', '),'mono');td(tr,d.own?'annoncé':(s.dns_use_shared?(d.used?'utilisé':'non utilisé'):'ignoré'),d.own||d.used?'ok':'mut');ds.appendChild(tr)}
$('dss').textContent=s.dns_use_shared?'Utilisation des DNS partagés activée (mesh dns shared off pour la couper).':'Utilisation des DNS partagés coupée (mesh dns shared on).';
$('exs').textContent=(s.exit_offering?'Ce nœud offre une sortie Internet'+(s.exit_offering_v6?' (IPv4 + IPv6)':'')+'. ':'')+(s.exit_selected?'Sortie choisie : '+((xs.find(x=>x.elected)||xs.find(x=>x.selected)||{}).name||'inconnue')+(s.exit_route_v6?' (IPv4 + IPv6)':'')+(s.exit_mode&&s.exit_mode!='fixe'?' ('+s.exit_mode+')':'')+(s.exit_route_on?'':' (injoignable : trafic direct)')+(s.exit_kill_switch?' · kill switch':'')+'. ':'')+'Choix : mesh exit use <nom> (CLI) ou l\u2019application Android.';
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
<script>
// Android : l'App Link « *.mortier.live » ne se vérifie pas (Android vérifie le domaine parent pour un joker),
// le lien resterait dans le navigateur. Une URL intent:// ouvre l'app par son schéma rustmesh://join?url=…
// (le fragment #ak= est encodé dans le paramètre), sinon la page des releases.
const u=location.href,rel='https://gitea.nuc.mortier.live/admin/homelab-vpn/releases';
document.getElementById('open').href=/Android/i.test(navigator.userAgent)
  ?'intent://join?url='+encodeURIComponent(u)+'#Intent;scheme=rustmesh;package=com.rustmesh.vpn;S.browser_fallback_url='+encodeURIComponent(rel)+';end'
  :u;
document.getElementById('cmd').textContent='mesh join '+u;</script>"##,
    )
}

/// Console d'administration réservée au réseau local (Contrats v17) : carte, nœuds, sorties, invitations.
pub fn console_page() -> String {
    page(
        "Console du mesh",
        r##"<style>main{max-width:1280px}td .sec{padding:3px 8px}</style><h1 id="t">Console du mesh</h1><p class="mut" id="sub">chargement…</p>
<div class="row" style="margin:8px 0"><button id="tabm">Mesh</button><button class="sec" id="tabf">Fédérations</button></div>
<div id="tab-mesh">
<div class="card"><h2>Inviter un appareil</h2>
<div class="row"><label>Validité<br><select id="ttl"><option value="900">15 min</option><option value="3600" selected>1 h</option><option value="86400">1 jour</option><option value="604800">7 jours</option></select></label>
<label>Utilisations<br><input id="uses" type="number" min="1" max="20" value="1" style="width:6em"></label>
<label>Note<br><input id="note" maxlength="80" placeholder="ex. téléphone de Léa"></label>
<label><input id="inv" type="checkbox"> peut inviter à son tour</label><label id="rl_wrap" style="display:none"><input id="rl" type="checkbox"> connexion Keycloak requise</label><button id="mk">Créer l'invitation</button></div>
<div id="out" style="display:none;margin-top:12px"><div class="row" style="align-items:start"><div class="qr" id="qr"></div><div style="flex:1;min-width:240px"><p>Scannez ce QR avec l'application rust-mesh, ou ouvrez le lien sur l'appareil :</p><p class="mono" id="link"></p><button class="sec" id="cp">Copier le lien</button> <span class="mut" id="exp"></span></div></div></div>
<p class="mut" id="imsg" style="margin:6px 0 0"></p></div>
<div class="card"><h2>Carte</h2><svg id="map" viewBox="0 0 600 340" width="100%" role="img" aria-label="Carte du mesh"></svg><div id="rel" style="margin-top:8px"></div><p class="mut" style="margin:4px 0 0">Vue de la réplique d'autorité qui répond. Vert : LAN, bleu : Internet direct, orange : relais. Cliquez un nœud pour voir ses liens.</p></div>
<div class="card"><h2>Nœuds</h2><label class="mut"><input id="showrev" type="checkbox"> afficher les identités révoquées</label>
<table><thead><tr><th>Nom</th><th>IP mesh</th><th>Rôles</th><th>Capacités</th><th>État</th><th>Chemin</th><th>RTT</th><th>Endpoint</th><th>NAT</th><th>Actions</th></tr></thead><tbody id="nodes"></tbody></table><p class="mut" id="nmsg" style="margin:6px 0 0"></p></div>
<div class="card"><h2>Sorties Internet</h2><table><thead><tr><th>Nom</th><th>IP mesh</th><th>État</th><th>Chemin</th><th>RTT</th><th>DNS</th></tr></thead><tbody id="exits"></tbody></table><p class="mut" style="margin:6px 0 0">Un appareil choisit sa sortie dans son application (Android) ou avec <code>mesh exit use &lt;nom&gt;</code>. Le rôle <code>exit</code> s'accorde ici ; le nœud doit aussi l'offrir (<code>MESH_EXIT_NODE=on</code>).</p></div>
<div class="card"><h2>DNS partagés</h2><table><thead><tr><th>Domaine</th><th>Nœud</th><th>Serveurs</th></tr></thead><tbody id="dsh"></tbody></table><p class="mut" style="margin:6px 0 0">Un nœud avec le rôle <code>dns</code> annonce <code>MESH_DNS_SHARE</code> (<code>priv.mortier.live=192.168.60.200</code>) ; les appareils du mesh y résolvent ces noms à travers le tunnel. Vue de la réplique qui répond.</p></div>
<div class="card"><h2>Invitations en cours</h2><table><thead><tr><th>Note</th><th>Créée par</th><th>Expire</th><th>Restant</th><th></th></tr></thead><tbody id="codes"></tbody></table></div>
</div>
<div id="tab-fed" style="display:none">
<div class="card"><h2>Proposer une fédération</h2>
<p class="mut" style="margin-top:0">Choisissez ce que ce mesh met à disposition de l'autre, puis donnez le lien (valable 15 minutes, usage unique) à l'administrateur de l'autre mesh : il le colle dans sa propre console.</p>
<div class="row"><label>Rôles exportés<br><input id="o_roles" placeholder="ex. exit, dns"></label><label>Nœuds exportés<br><input id="o_nodes" placeholder="ex. nas, imprimante"></label>
<label>Sous-réseaux<br><input id="o_subnets" placeholder="ex. 192.168.1.0/24"></label><label><input id="o_exits" type="checkbox"> sorties Internet</label>
<label>Durée de l'accord (jours)<br><input id="o_days" type="number" min="1" max="400" value="90" style="width:6em"></label><button id="o_mk">Créer l'offre</button></div>
<div id="o_out" style="display:none;margin-top:12px"><p>Lien à transmettre à l'autre administrateur :</p><p class="mono" id="o_link"></p><button class="sec" id="o_cp">Copier</button></div>
<p class="mut" id="o_msg" style="margin:6px 0 0"></p>
<table style="margin-top:8px"><thead><tr><th>Offre en attente</th><th>Exporte</th><th>Expire</th><th></th></tr></thead><tbody id="offers"></tbody></table></div>
<div class="card"><h2>Accepter une offre reçue</h2>
<div class="row"><label style="flex:1;min-width:280px">Lien reçu<br><input id="a_link" style="width:100%" placeholder="https://…/f/…#ak=…"></label><button class="sec" id="a_look">Voir l'offre</button></div>
<div id="a_det" style="display:none;margin-top:12px"><p id="a_txt"></p><p class="mut">Ce que CE mesh exporte en retour :</p>
<div class="row"><label>Rôles<br><input id="a_roles"></label><label>Nœuds<br><input id="a_nodes"></label><label>Sous-réseaux<br><input id="a_subnets"></label><label><input id="a_exits" type="checkbox"> sorties Internet</label><button id="a_ok">Signer et accepter</button></div></div>
<p class="mut" id="a_msg" style="margin:6px 0 0"></p></div>
<div class="card"><h2>Pairs étrangers vus</h2><table><thead><tr><th>Nœud</th><th>Mesh d'origine</th><th>IP</th><th>État</th><th>Chemin</th><th>RTT</th><th>Reçu</th><th>Émis</th></tr></thead><tbody id="fpeers"></tbody></table>
<p class="mut" style="margin:6px 0 0">Nœuds d'un mesh voisin acceptés par un accord actif (certificat vérifié avec la clé d'autorité de l'accord, nœud exporté, non révoqué). Vue de la réplique qui répond ; chaque appareil applique le même filtrage.</p></div>
<div class="card"><h2>Flux par accord</h2><table><thead><tr><th>Mesh pair</th><th>Pairs vus</th><th>Direct / relais</th><th>Octets entrants</th><th>Octets sortants</th><th>Paquets (in / out)</th><th>Sorties partagées utilisées</th></tr></thead><tbody id="ftraf"></tbody></table>
<p class="mut" id="ftr_note" style="margin:6px 0 0"></p></div>
<div class="card"><h2>Migration : accueillir un mesh voisin</h2><p class="mut" style="margin:0 0 6px">Sur le mesh d'accueil : créez une campagne (un code multi-usage, un seul usage par appareil) et donnez le lien à l'administrateur du mesh qui migre. Un accord actif entre les deux meshes est requis.</p>
<div class="row"><label>Libellé <input id="c_note" maxlength="80" placeholder="mesh qui migre"></label><label>Appareils <input id="c_n" type="number" min="1" max="500" value="10" style="width:5em"></label><label>Jours <input id="c_days" type="number" min="1" max="30" value="7" style="width:4em"></label><label class="mut"><input id="c_inv" type="checkbox"> droit d'inviter</label><button id="c_mk">Créer la campagne</button></div>
<div id="c_msg" class="mut"></div><table><thead><tr><th>Lien d'accueil</th><th>Libellé</th><th>Expire</th><th>Restant</th><th></th></tr></thead><tbody id="camps"></tbody></table>
<h2 style="margin-top:14px">Migration : rejoindre un autre mesh</h2><p class="mut" style="margin:0 0 6px">Sur le mesh qui disparaît : collez le lien d'accueil. Chaque appareil revérifie l'ordre (accord actif, empreinte de l'autorité) avant de rejoindre le nouveau mesh, puis quitte celui-ci. Un appareil peut refuser (<code>allow_migration = false</code>).</p>
<div class="row"><label>Lien d'accueil <input id="m_link" style="width:28em" class="mono"></label><label>Échéance (jours) <input id="m_days" type="number" min="1" max="30" value="7" style="width:4em"></label><label class="mut"><input id="m_leave" type="checkbox" checked> quitter ce mesh après</label><button id="m_go">Lancer la migration</button></div>
<div id="m_msg" class="mut"></div><div id="m_cur" style="display:none"><p id="m_txt" style="margin:6px 0"></p><table><thead><tr><th>Appareil</th><th>État</th><th>Détail</th><th>Vu</th></tr></thead><tbody id="mnodes"></tbody></table><button class="sec" id="m_cancel">Annuler la migration</button></div></div>
<div class="card"><h2>Accords de fédération</h2><table><thead><tr><th>Mesh pair</th><th>Empreinte</th><th>Nous exportons</th><th>Il exporte</th><th>Expire</th><th>Approuvé par</th><th>État</th><th></th></tr></thead><tbody id="feds"></tbody></table>
<p class="mut" id="f_msg" style="margin:6px 0 0">Un accord actif ouvre la confiance croisée : chaque appareil n'accepte que les nœuds exportés par le voisin et n'expose que ce que ce mesh exporte. La révocation (de l'un ou l'autre côté) coupe aussitôt les liens.</p></div>
</div>
<p class="mut">Console réservée au réseau local · <a href="/api/console/overview">JSON</a></p>
<script>
const $=id=>document.getElementById(id),H={'Content-Type':'application/json','X-Requested-With':'mesh-console'};
const fb=n=>{if(n==null)return'—';const u=['o','Ko','Mo','Go','To'];let i=0;while(n>=1024&&i<4){n/=1024;i++}return n.toFixed(i?1:0)+' '+u[i]};
const pth=p=>p=='lan'?'LAN':p=='internet'?'Internet':p=='relay'?'Relais':'—';
function td(tr,t,c){const d=document.createElement('td');d.textContent=t;if(c)d.className=c;tr.appendChild(d);return d}
function btn(t,cls,f){const b=document.createElement('button');b.textContent=t;b.className=cls||'sec';b.style.marginRight='4px';b.onclick=f;return b}
function svg(n,a,p){const e=document.createElementNS('http://www.w3.org/2000/svg',n);for(const k in a)e.setAttribute(k,a[k]);if(p)p.appendChild(e);return e}
async function call(m,u,b){const r=await fetch(u,{method:m,headers:H,body:b?JSON.stringify(b):undefined});const j=await r.json().catch(()=>({}));if(!r.ok)throw new Error(j.error||('erreur '+r.status));return j}
let last=null,sel=null;
function draw(o){const m=$('map');m.replaceChildren();const s=o.status;if(!s){const t=svg('text',{x:300,y:170,'text-anchor':'middle'},m);t.textContent='statut de la réplique indisponible';return}
const ns=o.nodes.filter(n=>!n.revoked).map(n=>({id:n.node_id,name:n.name,ip:n.mesh_ip,self:n.is_self,on:n.online}));
for(const e of s.topology||[])for(const k of [e.a,e.b])if(!ns.some(n=>n.id==k))ns.push({id:k,name:k.slice(0,8),ip:null,self:false,on:false});
if(!sel||!ns.some(n=>n.id==sel))sel=s.node_id;const cx=300,cy=165,n=ns.length;
ns.forEach((q,i)=>{const a=2*Math.PI*i/Math.max(n,1)-Math.PI/2;q.x=cx+190*Math.cos(a);q.y=cy+120*Math.sin(a)});
const by=new Map(ns.map(q=>[q.id,q])),es=s.topology||[];const col=e=>e.path=='lan'?'#16a34a':e.path=='internet'?'#2563eb':e.path=='relay'?'#d97706':'#98a2b3';
for(const e of es.slice().sort((x,y)=>(x.a==sel||x.b==sel)-(y.a==sel||y.b==sel))){const A=by.get(e.a),B=by.get(e.b);if(!A||!B)continue;const hl=e.a==sel||e.b==sel;
svg('line',{x1:A.x,y1:A.y,x2:B.x,y2:B.y,stroke:col(e),'stroke-width':hl?3:1.2,'stroke-opacity':hl?1:.45},m)}
for(const q of ns){const g=svg('g',{style:'cursor:pointer'},m);g.addEventListener('click',()=>{sel=q.id;draw(last)});
svg('circle',{cx:q.x,cy:q.y,r:q.self?13:10,fill:q.self?'#2563eb':q.on?'#16a34a':'#98a2b3',stroke:q.id==sel?'#f59e0b':'none','stroke-width':3},g);
const t=svg('text',{x:q.x,y:q.y+(q.y<cy?-18:26),'text-anchor':'middle'},g);t.textContent=q.name+(q.on||q.self?'':' (hors ligne)')}
const d=$('rel'),q=by.get(sel);d.replaceChildren();if(!q)return;const h=document.createElement('strong');h.textContent=q.name+(q.ip?' ('+q.ip+')':'')+' — relié à :';d.appendChild(h);
const ul=document.createElement('ul');for(const e of es.filter(e=>e.a==sel||e.b==sel)){const r=by.get(e.a==sel?e.b:e.a),li=document.createElement('li');li.textContent=(r?r.name:'?')+' · '+pth(e.path)+(e.rtt_ms!=null?' · '+e.rtt_ms+' ms':'');ul.appendChild(li)}
if(!ul.children.length){const li=document.createElement('li');li.className='mut';li.textContent='aucun lien connu';ul.appendChild(li)}d.appendChild(ul)}
function render(o){last=o;const s=o.status,mh=o.mesh;$('t').textContent='Mesh '+mh.name;
const live=o.nodes.filter(n=>!n.revoked),on=live.filter(n=>n.online).length;
$('sub').textContent='UUID '+mh.uuid+' · '+live.length+' nœud(s), '+on+' en ligne · public '+(mh.public_url||'—')+' · interne '+(mh.private_url||'—')+(s?' · réplique '+s.node_name:'');
const tb=$('nodes');tb.replaceChildren();for(const n of o.nodes){if(n.revoked&&!$('showrev').checked)continue;const tr=document.createElement('tr');if(n.revoked||!n.online)tr.style.opacity=n.revoked?'.45':'.7';
td(tr,n.name+(n.is_self?' (cette réplique)':''));td(tr,n.mesh_ip,'mono');td(tr,(n.roles||[]).map(r=>r==='exit'&&n.exit_v6?'exit (v6)':r).join(', ')||'—');td(tr,(n.capabilities||[]).map(c=>c==='ssh'?'ssh:'+(n.ssh_port||22):c==='screen'?'screen:'+(n.screen_proto||'vnc'):c).join(', ')||'—');
td(tr,n.revoked?'révoqué':n.online?'en ligne':'hors ligne',n.revoked?'bad':n.online?'ok':'warn');td(tr,pth(n.path));td(tr,n.rtt_ms!=null?n.rtt_ms+' ms':'—');td(tr,n.endpoint||'—','mono');td(tr,({aucun:'aucun',independant:'indépendant',dependant:'dépendant'}[n.nat_type])||'—');
const a=td(tr,'');const auth=(n.roles||[]).includes('authority');if(!n.revoked){for(const r of ['invite','exit','dns']){const has=(n.roles||[]).includes(r);
a.appendChild(btn((has?'− ':'+ ')+r,'sec',async()=>{try{await call('POST','/api/console/nodes/'+n.node_id+'/role',{role:r,grant:!has});$('nmsg').textContent='Rôle '+r+(has?' retiré à ':' accordé à ')+n.name+' : pris en compte à son prochain renouvellement (reconnexion du VPN sur Android).';tick()}catch(e){$('nmsg').textContent=e.message}}))}
if(!auth)a.appendChild(btn('Révoquer','sec',async()=>{const why=prompt('Révoquer '+n.name+' ? Il sera coupé du mesh. Motif :','perdu');if(why===null)return;try{await call('POST','/api/console/nodes/'+n.node_id+'/revoke',{reason:why});$('nmsg').textContent=n.name+' révoqué.';tick()}catch(e){$('nmsg').textContent=e.message}}))}
tb.appendChild(tr)}
const ex=$('exits');ex.replaceChildren();const xs=(s&&s.exit_nodes)||[];if(!xs.length){const tr=document.createElement('tr');td(tr,'aucune sortie annoncée','mut');ex.appendChild(tr)}
for(const x of xs){const tr=document.createElement('tr');if(!x.online)tr.style.opacity='.5';td(tr,x.name+(x.v6?' (IPv4+IPv6)':''));td(tr,x.mesh_ip||'—','mono');td(tr,x.online?'en ligne':'hors ligne',x.online?'ok':'warn');td(tr,x.path=='relay'?'Relais':x.path?'Direct':'—');td(tr,x.rtt_ms!=null?x.rtt_ms+' ms':'—');td(tr,x.dns||'—','mono');ex.appendChild(tr)}
const dsb=$('dsh');dsb.replaceChildren();const dl=[...((s&&s.dns_share_own)||[]).map(r=>({domain:r.domain,node:s.node_name,servers:r.servers})),...((s&&s.dns_shared)||[])];if(!dl.length){const tr=document.createElement('tr');td(tr,'aucun DNS partagé annoncé','mut');dsb.appendChild(tr)}
for(const d of dl){const tr=document.createElement('tr');td(tr,d.domain,'mono');td(tr,d.node);td(tr,(d.servers||[]).join(', '),'mono');dsb.appendChild(tr)}
const cb=$('codes');cb.replaceChildren();if(!o.codes.length){const tr=document.createElement('tr');td(tr,'aucune invitation en cours','mut');cb.appendChild(tr)}
for(const c of o.codes){const tr=document.createElement('tr');td(tr,(c.note||'—')+(c.can_invite?' (peut inviter)':''));td(tr,c.owner_name||'—');td(tr,new Date(c.expires_at*1000).toLocaleString());td(tr,c.uses_left+' / '+c.max_uses);
td(tr,'').appendChild(btn('Annuler','sec',async()=>{try{await call('DELETE','/api/console/codes/'+c.id);tick()}catch(e){$('imsg').textContent=e.message}}));cb.appendChild(tr)}
draw(o)}
let LOGIN_REQ=false;
async function needLogin(el){if(!LOGIN_REQ)return null;const s=await call('POST','/api/console/login/start',{});const u=s.verification_uri_complete||s.verification_uri;el.textContent='Connexion Keycloak : ouvrez '+u+' (code '+s.user_code+') puis revenez ici…';window.open(u,'_blank','noopener');for(let i=0;i<300;i++){await new Promise(r=>setTimeout(r,2000));const j=await call('GET','/api/console/login/'+s.login_id);if(j.state=='ok'){el.textContent='Connecté : '+j.identity;return s.login_id}if(j.state=='failed')throw new Error(j.error)}throw new Error('connexion expirée')}
function setLogin(v){LOGIN_REQ=!!v;$('rl_wrap').style.display=LOGIN_REQ?'':'none'}
async function tick(){try{const o=await(await fetch('/api/console/overview',{cache:'no-store'})).json();setLogin(o.login_required);render(o)}catch(e){$('sub').textContent='console indisponible : '+e.message}}
$('showrev').onchange=()=>last&&render(last);
$('mk').onclick=async()=>{$('imsg').textContent='';try{const c=await call('POST','/api/console/codes',{ttl_secs:+$('ttl').value,max_uses:+$('uses').value,note:$('note').value,can_invite:$('inv').checked,require_login:$('rl').checked});
$('qr').innerHTML=c.qr_svg||'';$('link').textContent=c.url;$('exp').textContent='expire le '+new Date(c.expires_at*1000).toLocaleString();$('out').style.display='';tick()}catch(e){$('imsg').textContent=e.message}};
$('cp').onclick=()=>navigator.clipboard&&navigator.clipboard.writeText($('link').textContent).then(()=>{$('cp').textContent='Copié'});
const LST=v=>v.split(',').map(x=>x.trim()).filter(Boolean);
const rdx=p=>({roles:LST($(p+'_roles').value),nodes:LST($(p+'_nodes').value),subnets:LST($(p+'_subnets').value),exits:$(p+'_exits').checked});
const exT=e=>{const r=[];if(e.roles&&e.roles.length)r.push('rôles '+e.roles.join(', '));if(e.nodes&&e.nodes.length)r.push('nœuds '+e.nodes.join(', '));if(e.subnets&&e.subnets.length)r.push('réseaux '+e.subnets.join(', '));if(e.exits)r.push('sorties Internet');return r.join(' · ')||'rien'};
const dt=s=>new Date(s*1000).toLocaleDateString();
const FST={active:['actif','ok'],pending:['à venir','warn'],expired:['expiré','mut'],revoked:['révoqué','bad'],invalid:['invalide','bad']};
function tab(f){$('tab-mesh').style.display=f?'none':'';$('tab-fed').style.display=f?'':'none';$('tabm').className=f?'sec':'';$('tabf').className=f?'':'sec';if(f){fedTick();migTick()}}
$('tabm').onclick=()=>tab(false);$('tabf').onclick=()=>tab(true);
async function migTick(){try{const o=await(await fetch('/api/console/migration',{cache:'no-store'})).json();
const cb=$('camps');cb.replaceChildren();if(!o.campaigns.length){const tr=document.createElement('tr');td(tr,'aucune campagne','mut');cb.appendChild(tr)}
for(const x of o.campaigns){const tr=document.createElement('tr');td(tr,x.url,'mono');td(tr,x.note);td(tr,dt(x.expires_at));td(tr,x.uses_left+' / '+x.max_uses);td(tr,'').appendChild(btn('Révoquer','sec',async()=>{try{await call('DELETE','/api/console/codes/'+x.id);migTick()}catch(e){$('c_msg').textContent=e.message}}));cb.appendChild(tr)}
const m=o.migration||{};$('m_cur').style.display=m.order?'':'none';if(m.order){const c=m.counts||{};$('m_txt').textContent='Ordre n°'+m.order.serial+' vers « '+m.order.to_mesh+' » (empreinte '+m.order.to_fingerprint+'), échéance '+dt(m.order.deadline)+(m.order.leave_after_join?', quitter ce mesh ensuite':', rester dans ce mesh')+'. En attente : '+(c.pending||0)+', rejoint : '+(c.joined||0)+', quitté : '+(c.left||0)+', échec : '+(c.failed||0)+'.';
const nb=$('mnodes');nb.replaceChildren();for(const n of m.nodes){const tr=document.createElement('tr');td(tr,n.name);td(tr,n.state,n.state=='failed'?'warn':(n.state=='pending'?'mut':'ok'));td(tr,n.detail||'—');td(tr,n.at?dt(n.at):'—');nb.appendChild(tr)}}
}catch(e){$('m_msg').textContent='indisponible : '+e.message}}
$('c_mk').onclick=async()=>{$('c_msg').textContent='';try{const c=await call('POST','/api/console/migration/campaigns',{note:$('c_note').value,devices:+$('c_n').value,days:+$('c_days').value,can_invite:$('c_inv').checked});$('c_msg').textContent='Campagne créée : donnez ce lien à l\'administrateur du mesh qui migre : '+c.url;migTick()}catch(e){$('c_msg').textContent=e.message}};
$('m_go').onclick=async()=>{$('m_msg').textContent='';if(!confirm('Ordonner à tous les appareils de ce mesh de rejoindre le mesh du lien ?'))return;try{const r=await call('POST','/api/console/migration/start',{join_link:$('m_link').value,days:+$('m_days').value,leave_after_join:$('m_leave').checked});$('m_msg').textContent='Migration lancée vers « '+r.to_mesh+' ».';$('m_link').value='';migTick()}catch(e){$('m_msg').textContent=e.message}};
$('m_cancel').onclick=async()=>{try{await call('DELETE','/api/console/migration');$('m_msg').textContent='Migration annulée (les appareils déjà passés restent dans le nouveau mesh).';migTick()}catch(e){$('m_msg').textContent=e.message}};
async function fedTick(){try{const o=await(await fetch('/api/console/federation',{cache:'no-store'})).json();setLogin(o.login_required);
const fp=$('fpeers');fp.replaceChildren();const fps=((last&&last.status&&last.status.peers)||[]).filter(p=>p.mesh);if(!fps.length){const tr=document.createElement('tr');td(tr,'aucun pair étranger vu','mut');fp.appendChild(tr)}
for(const p of fps){const tr=document.createElement('tr');if(p.offline)tr.style.opacity='.5';td(tr,p.name);td(tr,p.mesh);td(tr,p.mesh_ip||'—','mono');td(tr,p.state=='connected'?'connecté':p.state,p.state=='connected'?'ok':'warn');td(tr,pth(p.path));td(tr,p.rtt_ms!=null?p.rtt_ms+' ms':'—');td(tr,fb(p.rx_bytes));td(tr,fb(p.tx_bytes));fp.appendChild(tr)}
const fdb=$('feds');fdb.replaceChildren();if(!o.federations.length){const tr=document.createElement('tr');td(tr,'aucun accord','mut');fdb.appendChild(tr)}
for(const f of o.federations){const tr=document.createElement('tr');if(f.state!='active')tr.style.opacity='.6';td(tr,f.peer_name+' ('+f.peer_ipv4_range+')');td(tr,f.peer_fingerprint,'mono');td(tr,exT(f.exports_out));td(tr,exT(f.exports_in));
td(tr,dt(f.not_after));td(tr,(f.signed_by_local?'nous : '+f.signed_by_local:'')+(f.signed_by_local&&f.signed_by_peer?' · ':'')+(f.signed_by_peer?'eux : '+f.signed_by_peer:'')||'—','mut');const st=FST[f.state]||[f.state,''];td(tr,st[0]+(f.revoked_by?' par '+f.revoked_by:''),st[1]);const a=td(tr,'');
if(f.state=='active'||f.state=='pending')a.appendChild(btn('Révoquer','sec',async()=>{if(!confirm('Révoquer l\'accord avec '+f.peer_name+' ?'))return;try{const r=await call('POST','/api/console/federation/'+f.peer_mesh_id+'/'+f.serial+'/revoke',{});$('f_msg').textContent='Accord révoqué'+(r.peer_notified?' ; l\'autre autorité est prévenue.':' ; l\'autre autorité est injoignable, prévenez son administrateur.');fedTick()}catch(e){$('f_msg').textContent=e.message}}));fdb.appendChild(tr)}
const ft=$('ftraf');ft.replaceChildren();if(!o.federations.length){const tr=document.createElement('tr');td(tr,'aucun accord','mut');ft.appendChild(tr)}
for(const f of o.federations){const q=f.traffic||{};const tr=document.createElement('tr');if(f.state!='active')tr.style.opacity='.6';td(tr,f.peer_name);td(tr,String(q.peers_seen||0));td(tr,(q.peers_direct||0)+' / '+(q.peers_relay||0));td(tr,fb(q.rx_bytes||0));td(tr,fb(q.tx_bytes||0));td(tr,(q.rx_packets||0)+' / '+(q.tx_packets||0));td(tr,String(q.exits_used||0));ft.appendChild(tr)}
$('ftr_note').textContent=o.traffic_node?'Compteurs depuis le démarrage de la réplique d\'autorité « '+o.traffic_node+' » qui sert cette console : ils ne comptent que le trafic vu par ce nœud (la console n\'interroge pas les autres appareils). Rien n\'est conservé après un redémarrage.':'Statut de la réplique indisponible : aucun compteur.';
const ob=$('offers');ob.replaceChildren();if(!o.offers.length){const tr=document.createElement('tr');td(tr,'aucune offre en attente','mut');ob.appendChild(tr)}
for(const x of o.offers){const tr=document.createElement('tr');td(tr,x.url,'mono');td(tr,exT(x.exports));td(tr,new Date(x.expires_at*1000).toLocaleTimeString());td(tr,'').appendChild(btn('Annuler','sec',async()=>{try{await call('DELETE','/api/console/federation/offers/'+x.id);fedTick()}catch(e){$('o_msg').textContent=e.message}}));ob.appendChild(tr)}
}catch(e){$('f_msg').textContent='indisponible : '+e.message}}
$('o_mk').onclick=async()=>{$('o_msg').textContent='';try{const lid=await needLogin($('o_msg'));const c=await call('POST','/api/console/federation/offers',{exports:rdx('o'),duration_days:+$('o_days').value,login_id:lid});$('o_link').textContent=c.url;$('o_out').style.display='';fedTick()}catch(e){$('o_msg').textContent=e.message}};
$('o_cp').onclick=()=>navigator.clipboard&&navigator.clipboard.writeText($('o_link').textContent).then(()=>{$('o_cp').textContent='Copié'});
$('a_look').onclick=async()=>{$('a_msg').textContent='';$('a_det').style.display='none';try{const v=await call('POST','/api/console/federation/preview',{link:$('a_link').value});
$('a_txt').textContent='Le mesh « '+v.peer.name+' » (empreinte '+v.peer.fingerprint+', plage '+v.peer.ipv4_range+') propose : '+exT(v.exports_offered)+', jusqu\'au '+dt(v.not_after)+'. Vérifiez l\'empreinte auprès de son administrateur.';$('a_det').style.display=''}catch(e){$('a_msg').textContent=e.message}};
$('a_ok').onclick=async()=>{$('a_msg').textContent='';try{const lid=await needLogin($('a_msg'));const r=await call('POST','/api/console/federation/accept',{link:$('a_link').value,exports:rdx('a'),login_id:lid});$('a_msg').textContent='Accord signé par les deux autorités avec '+r.peer+'.';$('a_det').style.display='none';$('a_link').value='';fedTick()}catch(e){$('a_msg').textContent=e.message}};
tick();setInterval(tick,5000);setInterval(()=>{if($('tab-fed').style.display!='none'){fedTick();migTick()}},5000);
</script>"##,
    )
}

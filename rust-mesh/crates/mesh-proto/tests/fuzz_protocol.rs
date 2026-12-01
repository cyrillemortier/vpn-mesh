//! Suite de fuzzing déterministe et de mutation d'octets du protocole `mesh-proto`.
//!
//! Vérifie qu'aucune entrée malformée, tronquée, surdimensionnée ou altérée ne provoque
//! de panique ni d'acceptation indue sur l'ensemble des parseurs publics du protocole.

use std::net::Ipv4Addr;

use mesh_core::{
    ByteBuf, ContextMember, InviteBody, InviteId, JoinRequestBody, Key32, MemberCert, MeshContext, MeshId, MeshParams,
    NodeId, RevocationList, RevokedEntry,
};
use mesh_crypto::DeviceIdentity;
use mesh_proto::relay::{build_hello as build_relay_hello, decode_hello as decode_relay_hello};
use mesh_proto::{
    ContextAssembler, ContextChunk, Hello, JoinResult, MAGIC, Message, OnlineJoin, RelayFrame, RenewResult, encode,
    encode_context_chunk, encode_join_request, encode_join_response, encode_relay_frame, encode_renew_request,
    encode_renew_response, encode_revocations, is_control, open, open_context_chunk, open_join_request,
    open_join_response, open_relay_frame, open_renew_request, open_renew_response, open_revocations,
    open_revocations_any, open_with, peek_kind, sanitize_capabilities, split_context,
};

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_usize(&mut self, max: usize) -> usize {
        if max == 0 { 0 } else { (self.next_u64() as usize) % max }
    }

    fn fill(&mut self, buf: &mut [u8]) {
        for b in buf.iter_mut() {
            *b = (self.next_u64() & 0xFF) as u8;
        }
    }
}

fn fixture() -> (DeviceIdentity, MeshParams, DeviceIdentity, mesh_core::SignedCert, NodeId) {
    let authority = DeviceIdentity::generate().unwrap();
    let mesh = MeshParams {
        version: 1,
        mesh_id: MeshId([0x42; 16]),
        name: "fuzz-mesh".into(),
        address_space: "10.73.0.0/16".parse().unwrap(),
        authority_key: authority.public(),
        epoch: 1,
        created_at: 1_000,
    };
    let node = DeviceIdentity::generate().unwrap();
    let node_id = NodeId([0x11; 16]);
    let cert_body = MemberCert {
        version: 1,
        mesh_id: mesh.mesh_id,
        node_id,
        name: "node-a".into(),
        identity_key: node.public(),
        wg_key: Key32([0x22; 32]),
        mesh_ip: Ipv4Addr::new(10, 73, 0, 2),
        routes: vec![],
        roles: vec!["member".into()],
        issued_at: 1_000,
        expires_at: Some(9_000_000),
        serial: 1,
        owner: None,
        owner_sub: None,
    };
    let cert = mesh_crypto::sign_cert(&authority, &cert_body).unwrap();
    (authority, mesh, node, cert, node_id)
}

fn exercise_all_parsers(pkt: &[u8], mesh: &MeshParams, auth_key: &Key32, node_key: &Key32) {
    let now_ms = 2_000_000;
    let _ = is_control(pkt);
    let _ = peek_kind(pkt);
    let _ = open(pkt, mesh, now_ms);
    let _ = open_with(pkt, mesh, now_ms, |_| Some(*auth_key));
    let _ = open_join_request(pkt, now_ms);
    let _ = open_join_response(pkt, auth_key, now_ms);
    let _ = open_revocations(pkt, mesh, now_ms);
    let _ = open_revocations_any(pkt, now_ms);
    let _ = open_renew_request(pkt, mesh, now_ms);
    let _ = open_renew_response(pkt, auth_key, now_ms);
    let _ = open_relay_frame(pkt, now_ms, |_| Some(*node_key));
    let _ = open_context_chunk(pkt, now_ms);
    let _ = decode_relay_hello(pkt);
}

#[test]
fn fuzz_corpus_aleatoire_et_cbor_sans_panique() {
    let (authority, mesh, node, _cert, _id) = fixture();
    let auth_key = authority.public();
    let node_key = node.public();
    let mut rng = Rng(0xC0DE_5EED_2026_1201);

    // Cas limites fixes : vide, MAGIC seul, tailles variées, octets extrêmes (0x00, 0xFF, 0xBF CBOR indéfini).
    let edge_cases: Vec<Vec<u8>> = vec![
        vec![],
        vec![0xFF],
        MAGIC.to_vec(),
        [MAGIC.as_slice(), &[0xBF, 0xBF, 0xBF, 0xBF]].concat(),
        [MAGIC.as_slice(), &[0xFF; 64]].concat(),
        [MAGIC.as_slice(), &[0x00; 256]].concat(),
        [MAGIC.as_slice(), &vec![0xA1; 4096]].concat(),
        vec![0x59, 0xFF, 0xFF, 0x00],
    ];
    for case in &edge_cases {
        exercise_all_parsers(case, &mesh, &auth_key, &node_key);
    }

    // 500 paquets pseudo-aléatoires (avec et sans MAGIC) couvrant tailles 0..=1600 octets.
    let mut buf = Vec::with_capacity(1604);
    for i in 0..500 {
        buf.clear();
        if i % 3 != 0 {
            buf.extend_from_slice(&MAGIC);
        }
        let len = rng.next_usize(1600);
        let start = buf.len();
        buf.resize(start + len, 0);
        rng.fill(&mut buf[start..]);
        exercise_all_parsers(&buf, &mesh, &auth_key, &node_key);
    }
}

#[test]
fn mutation_octets_paquets_valides_rejette_toute_alteration() {
    let (authority, mesh, node, cert, id) = fixture();
    let now_ms = 2_000_000;

    // 1. Hello
    let hello_msg = Message::Hello(Hello {
        cert: cert.clone(),
        local_endpoints: vec!["192.168.1.10:51820".parse().unwrap()],
        observed_addr: None,
        hints: vec![],
        reply: false,
        crl_version: 1,
        links: vec![],
        relay_clients: vec![],
        relay_url: None,
        exit: None,
        ctx_version: Some(1),
        nat: None,
        dns_share: vec![],
        capabilities: vec![],
        ssh_port: None,
        ssh_host_key: None,
        screen_proto: None,
        screen_port: None,
    });
    let pkt_hello = encode(&node, id, now_ms, &hello_msg).unwrap();
    assert!(open(&pkt_hello, &mesh, now_ms).is_ok());

    // 2. JoinRequest
    let jr_body = JoinRequestBody {
        version: 1,
        node_id: id,
        name: "joiner".into(),
        identity_key: node.public(),
        wg_key: Key32([0x33; 32]),
        created_at: 2_000,
        replaces: vec![],
    };
    let jr = mesh_crypto::sign_join_request(&node, &jr_body).unwrap();
    let inv_body = InviteBody {
        version: 1,
        mesh: mesh.clone(),
        invite_id: InviteId([0x77; 16]),
        issuer: NodeId([1; 16]),
        seeds: vec!["127.0.0.1:51820".into()],
        roles: vec!["member".into()],
        routes: vec![],
        max_uses: 1,
        created_at: 1_000,
        expires_at: 9_000_000,
        cert_ttl_secs: None,
        requires_oidc: false,
        oidc_issuer: None,
        oidc_client_id: None,
    };
    let inv = mesh_crypto::sign_invite(&authority, &inv_body).unwrap();
    let pkt_jr = encode_join_request(&node, id, now_ms, &OnlineJoin { request: jr, invite: inv, id_token: None }).unwrap();
    assert!(open_join_request(&pkt_jr, now_ms).is_ok());

    // 3. JoinResponse
    let pkt_jresp = encode_join_response(&authority, NodeId([1; 16]), now_ms, &JoinResult { bundle: None, error: Some("ok".into()) }).unwrap();
    assert!(open_join_response(&pkt_jresp, &authority.public(), now_ms).is_ok());

    // 4. Revocations
    let crl = RevocationList {
        mesh_id: mesh.mesh_id,
        version: 2,
        entries: vec![RevokedEntry { node_id: NodeId([9; 16]), reason: "test".into(), revoked_at: 1_500 }],
        issued_at: 1_500,
    };
    let signed_crl = mesh_crypto::sign_revocations(&authority, &crl).unwrap();
    let pkt_crl = encode_revocations(&node, id, now_ms, &signed_crl).unwrap();
    assert!(open_revocations(&pkt_crl, &mesh, now_ms).is_ok());

    // 5. RenewRequest & RenewResponse
    let pkt_rreq = encode_renew_request(&node, id, now_ms, &cert).unwrap();
    assert!(open_renew_request(&pkt_rreq, &mesh, now_ms).is_ok());
    let pkt_rresp = encode_renew_response(&authority, NodeId([1; 16]), now_ms, &RenewResult { cert: Some(cert.clone()), error: None }).unwrap();
    assert!(open_renew_response(&pkt_rresp, &authority.public(), now_ms).is_ok());

    // 6. RelayFrame
    let pkt_rf = encode_relay_frame(&node, id, now_ms, &RelayFrame { src: id, dest: NodeId([2; 16]), payload: ByteBuf(vec![1, 2, 3, 4]) }).unwrap();
    assert!(open_relay_frame(&pkt_rf, now_ms, |_| Some(node.public())).is_ok());

    // 7. ContextChunk
    let ctx = MeshContext {
        mesh: mesh.clone(),
        version: 1,
        issued_at: 1_500,
        members: vec![ContextMember {
            node_id: id,
            name: "node-a".into(),
            mesh_ip: Ipv4Addr::new(10, 73, 0, 2),
            identity_key: node.public(),
            roles: vec!["member".into()],
            serial: 1,
        }],
        crl_version: 0,
        crl: None,
        voters: vec![],
        entry_points: Default::default(),
        dns: Default::default(),
        federation: Default::default(),
    };
    let signed_ctx = mesh_crypto::sign_context(&authority, &ctx).unwrap();
    let chunks = split_context(&signed_ctx, 1);
    let pkt_chunk = encode_context_chunk(&node, id, now_ms, &chunks[0]).unwrap();
    assert!(open_context_chunk(&pkt_chunk, now_ms).is_ok());

    // 8. Relay WebSocket ClientHello
    let pkt_ws = build_relay_hello(&node, &cert, &mesh.mesh_id, 2_000).unwrap();
    assert!(decode_relay_hello(&pkt_ws).is_ok());

    // Mutation systématique : inverser 1 bit sur chaque octet des paquets signés ne doit jamais paniquer,
    // et toute altération des paquets vérifiés cryptographiquement doit être rejetée.
    let auth_pk = authority.public();
    let node_pk = node.public();
    for pos in 0..pkt_hello.len() {
        let mut mutated = pkt_hello.clone();
        mutated[pos] ^= 0x01;
        assert!(open(&mutated, &mesh, now_ms).is_err(), "Hello altéré à l'octet {pos} accepté !");
    }
    for pos in 0..pkt_jr.len() {
        let mut mutated = pkt_jr.clone();
        mutated[pos] ^= 0x80;
        assert!(open_join_request(&mutated, now_ms).is_err(), "JoinRequest altéré à l'octet {pos} accepté !");
    }
    for pos in 0..pkt_rreq.len() {
        let mut mutated = pkt_rreq.clone();
        mutated[pos] ^= 0x40;
        assert!(open_renew_request(&mutated, &mesh, now_ms).is_err(), "RenewRequest altéré à l'octet {pos} accepté !");
    }
    for pos in 0..pkt_rf.len() {
        let mut mutated = pkt_rf.clone();
        mutated[pos] ^= 0x04;
        assert!(open_relay_frame(&mutated, now_ms, |_| Some(node_pk)).is_err(), "RelayFrame altéré à l'octet {pos} accepté !");
    }

    // Troncatures systématiques sur tous les types de paquets : aucune panique.
    for sample in [&pkt_hello, &pkt_jr, &pkt_jresp, &pkt_crl, &pkt_rreq, &pkt_rresp, &pkt_rf, &pkt_chunk, &pkt_ws] {
        for cut in 0..sample.len() {
            exercise_all_parsers(&sample[..cut], &mesh, &auth_pk, &node_pk);
        }
    }
}

#[test]
fn fuzz_context_assembler_et_sanitizers_sans_panique() {
    let mut asm = ContextAssembler::default();
    let mut rng = Rng(0xABCD_1234_5678_9EF0);
    for _ in 0..500 {
        let version = rng.next_u64() % 5;
        let total = (rng.next_u64() % 8) as u16;
        let index = (rng.next_u64() % 10) as u16;
        let len = rng.next_usize(128);
        let mut data = vec![0u8; len];
        rng.fill(&mut data);
        let _ = asm.push(ContextChunk { version, index, total, data: ByteBuf(data) });
    }
    // Sanitizers avec entrées invalides / contrôle / Unicode / surdimensionnées.
    let bad_caps = vec![
        "".into(),
        "files".into(),
        "FILES".into(),
        "bad\ncap".into(),
        "a".repeat(200),
        "ssh".into(),
        "screen".into(),
    ];
    let clean = sanitize_capabilities(&bad_caps);
    assert!(clean.iter().all(|c| !c.is_empty() && !c.contains('\n')));
}

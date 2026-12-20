//! Signing in to a server that asks for it itself (`signin.rs` in kweb's Servo): what its
//! header asks for, and what is answered.

use net::signin::{answerable, challenges, SignedIn};

/// The examples of RFC 7616, section 3.9.1.
#[test]
fn digests_as_the_rfc_has_them() {
    let challenge = |algorithm: &str| {
        format!(
            "Digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm={algorithm}, \
             nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\""
        )
    };
    let asked = challenges(&format!("{}, {}", challenge("SHA-256"), challenge("MD5")));
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].realm(), "http-auth@example.org");
    assert_eq!(answerable(&asked), Some(&asked[0]), "the stronger of the two");
    let client_nonce = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";
    for (challenge, response) in
        [(&asked[0], "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1"), (&asked[1], "8ca523f5e9506fed4657c9700eebdbec")]
    {
        let mut signed_in = SignedIn::new(challenge, "Mufasa".into(), "Circle of Life".into());
        let header = signed_in.header("GET", "/dir/index.html", client_nonce);
        assert!(header.contains(&format!("response=\"{response}\"")), "{header}");
        assert!(header.contains("nc=00000001"), "{header}");
        assert!(signed_in.header("GET", "/", "x").contains("nc=00000002"), "each use of the nonce is counted");
    }
}

/// The example of RFC 2069 (as its erratum has it): no algorithm, no count.
#[test]
fn digests_of_the_oldest_kind() {
    let asked = challenges("Digest realm=\"testrealm@host.com\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"");
    let header = SignedIn::new(&asked[0], "Mufasa".into(), "CircleOfLife".into()).header("GET", "/dir/index.html", "x");
    assert!(header.contains("response=\"1949323746fe6a43ef61f9606e7febea\""), "{header}");
    assert!(!header.contains("nc=") && !header.contains("algorithm"), "{header}");
}

#[test]
fn challenges_are_told_apart() {
    let asked = challenges("Negotiate, Basic realm=\"a \\\"quoted\\\", one\", charset=UTF-8, NTLM abc==, Digest nonce=n");
    let schemes: Vec<&str> = asked.iter().map(|c| &*c.scheme).collect();
    assert_eq!(schemes, ["negotiate", "basic", "ntlm", "digest"]);
    assert_eq!(asked[1].realm(), "a \"quoted\", one");
    assert_eq!(answerable(&asked).map(|c| &*c.scheme), Some("digest"));
    assert_eq!(answerable(&challenges("Negotiate")), None);
    assert_eq!(answerable(&challenges("Digest realm=x, nonce=y, qop=auth-int")), None);
    for nonsense in ["", ",", "= , \"x\" ,,", "Basic realm=\"never ends", "\u{e9}\u{e9}, Basic", "Digest =,=,=", "a=b"] {
        challenges(nonsense);
    }
    assert_eq!(challenges("= , \"x\" ,, Basic").len(), 1);
}

#[test]
fn basic_is_utf8() {
    let asked = challenges("Basic realm=\"x\", charset=\"UTF-8\"");
    // (RFC 7617, section 2.1.)
    assert_eq!(SignedIn::new(&asked[0], "test".into(), "123£".into()).header("GET", "/", "x"), "Basic dGVzdDoxMjPCow==");
}

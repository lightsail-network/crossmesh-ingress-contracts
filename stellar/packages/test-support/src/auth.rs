//! Real account signatures and authorization entries for the host's enforcing mode.
use ed25519_dalek::Signer;
pub use ed25519_dalek::SigningKey;
use soroban_sdk::xdr::{
    AccountId, HashIdPreimage, HashIdPreimageSorobanAuthorization, InvokeContractArgs, Limits, PublicKey, ScAddress,
    ScBytes, ScMap, ScMapEntry, ScSymbol, ScVal, ScVec, SorobanAddressCredentials, SorobanAuthorizationEntry,
    SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials, StringM, Uint256, VecM, WriteXdr,
};
use soroban_sdk::{Address, Bytes, Env, TryFromVal, Val, Vec};

/// Create a classic account whose master key can sign authorization entries.
pub fn create_signing_account(env: &Env, key: &SigningKey, xlm: i64) -> Address {
    let pk = Uint256(key.verifying_key().to_bytes());
    let sc = ScAddress::Account(AccountId(PublicKey::PublicKeyTypeEd25519(pk)));
    let address = Address::try_from_val(env, &sc).unwrap();
    super::create_account(env, &address, xlm);
    address
}

/// The signature a classic account presents: `Vec<AccountEd25519Signature { public_key, signature }>`.
pub fn account_signature(key: &SigningKey, payload: [u8; 32]) -> ScVal {
    let sym = |s: &str| ScVal::Symbol(ScSymbol(StringM::try_from(s).unwrap()));
    let bytes = |b: &[u8]| ScVal::Bytes(ScBytes(b.to_vec().try_into().unwrap()));
    let entry = ScVal::Map(Some(ScMap(
        std::vec![
            ScMapEntry {
                key: sym("public_key"),
                val: bytes(&key.verifying_key().to_bytes()),
            },
            ScMapEntry {
                key: sym("signature"),
                val: bytes(&key.sign(&payload).to_bytes()),
            },
        ]
        .try_into()
        .unwrap(),
    )));
    ScVal::Vec(Some(ScVec(std::vec![entry].try_into().unwrap())))
}

/// Authorize a single contract call, signing the same payload the host will verify.
pub fn auth_entry(
    credential: &Address,
    nonce: i64,
    contract: &Address,
    function: &str,
    args: Vec<Val>,
    sign: impl FnOnce([u8; 32]) -> ScVal,
) -> SorobanAuthorizationEntry {
    let env = credential.env();
    let expiry = env.ledger().sequence() + 100;
    let invocation = SorobanAuthorizedInvocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: ScAddress::from(contract.clone()),
            function_name: function.try_into().unwrap(),
            args: args.into(),
        }),
        sub_invocations: VecM::default(),
    };
    let preimage = HashIdPreimage::SorobanAuthorization(HashIdPreimageSorobanAuthorization {
        network_id: env.ledger().network_id().to_array().into(),
        nonce,
        signature_expiration_ledger: expiry,
        invocation: invocation.clone(),
    });
    let xdr = preimage.to_xdr(Limits::none()).unwrap();
    let payload = env.crypto().sha256(&Bytes::from_slice(env, &xdr)).to_array();
    SorobanAuthorizationEntry {
        credentials: SorobanCredentials::Address(SorobanAddressCredentials {
            address: ScAddress::from(credential.clone()),
            nonce,
            signature_expiration_ledger: expiry,
            signature: sign(payload),
        }),
        root_invocation: invocation,
    }
}

use crate::{Desk,settings::Settings};
use cloak_core::{
    provider_catalog::{CatalogModelEntry,SignedCatalog},
    provider_registry::{AccountLinkage,ExecutionLocation,PaymentVisibility,PlaintextAccess,ProviderDefinition,ProviderRegistry,RetentionPolicyKind,VerificationStatus},
    security_profile::{PlatformKind,SecurityProfile},spend_guard::{SpendLedger,SpendPolicy},PearlResidency
};
pub use cloak_core::security_profile::DoorRoute as Route;
use cloak_door::CloudRouteSettings;
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet},path::Path,sync::{Arc,LazyLock}};
use zeroize::Zeroizing;

pub static CATALOG:LazyLock<SignedCatalog>=LazyLock::new(SignedCatalog::bundled);
pub fn routes()->impl Iterator<Item=Route>{Route::ALL.into_iter().filter(|r|r.is_cloud())}
pub fn provider(route:Route)->&'static ProviderDefinition{
    ProviderRegistry::bundled().for_route(route).expect("each built-in route has a definition")
}
pub fn models(route:Route)->impl Iterator<Item=&'static CatalogModelEntry>{
    CATALOG.models.iter().filter(move|m|m.provider_id==provider(route).id)
}
pub fn mark(route:Route)->&'static str{
    use Route::*;
    match route{Tempo=>"boundless",PrimeInference=>"prime",OpenGradientPrivate|OpenGradientVerified=>"opengradient",
        OrbioGateway|OrbioIncognito=>"orbio",_=>route.as_str()}
}
pub fn title(route:Route)->&'static str{if route==Route::Tempo{"Boundless · Tempo"}else{route.provider_name()}}
pub fn in_enclave(route:Route)->bool{matches!(provider(route).privacy_matrix.plaintext_access,PlaintextAccess::EnclaveAfterAttestedE2ee)}
pub fn account_key(route:Route)->bool{
    use Route::*;
    matches!(route,Near|PrimeInference|OpenRouter|Engy|DeepInfra|AkashMl|Malibu|Chutes|Phala|Pearl|Venice|Surplus)
}
pub fn uses_balance(route:Route)->bool{
    use Route::*;
    matches!(route,Tempo|OpenGradientVerified|Zkapi|Antseed)
}
pub fn who(route:Route)->&'static str{
    match provider(route).privacy_matrix.plaintext_access{
        PlaintextAccess::DeviceOnly=>"Only this device",
        PlaintextAccess::EnclaveAfterAttestedE2ee=>"Attested enclave after encryption",
        PlaintextAccess::ServingHostOnly=>"Serving host",
        PlaintextAccess::GatewayAndServingHost=>"Gateway and serving host",
        PlaintextAccess::RouterMemoryAndHost=>"Router memory and serving host",
    }
}
pub fn facts(route:Route)->[(&'static str,String);6]{
    let m=&provider(route).privacy_matrix;
    [
        ("Where it runs",match m.execution_location{
            ExecutionLocation::ThisDevice=>"This device",ExecutionLocation::ExternalLoopback=>"External app on this device",ExecutionLocation::DirectCloudHost=>"Provider’s servers",ExecutionLocation::RoutedGatewayAndHost=>"Gateway and serving host"
        }.into()),
        ("Who can read the prompt",who(route).into()),
        ("Account link",match m.account_linkage{
            AccountLinkage::None=>"No account",AccountLinkage::UnlinkableZkTicket=>"Single-use ticket",AccountLinkage::SingleWallet=>"Wallet address",AccountLinkage::AccountApiKey=>"Provider account"
        }.into()),
        ("Retention",match m.retention_policy.kind{
            RetentionPolicyKind::LocalOnly=>"Local only".into(),RetentionPolicyKind::ZeroRetentionVerified=>"Zero retention, verified in the catalog".into(),
            RetentionPolicyKind::ZeroRetentionContract=>"Zero retention by contract".into(),
            RetentionPolicyKind::TransientWithErrorLogException{days}=>format!("Error logs may remain for {days} days"),
            RetentionPolicyKind::SafetyRetentionPossible=>"May retain content for safety".into(),
            RetentionPolicyKind::ProviderStandard=>"Provider’s standard policy".into(),RetentionPolicyKind::Unknown=>"No published duration in this catalog".into()
        }),
        ("Proof available",match m.verification_status{
            VerificationStatus::LocalRuntime=>"Local runtime",VerificationStatus::HardwareAttestedVerified=>"Hardware attestation",
            VerificationStatus::SignatureVerified=>"Signed response",VerificationStatus::ProofReceivedUnverified=>"Evidence only, requires separate verification",VerificationStatus::None=>"No independent proof"
        }.into()),
        ("Payment visibility",match m.payment_visibility{
            PaymentVisibility::FreeLocal=>"Free on this device",PaymentVisibility::UnlinkableEthDeposit=>"ETH deposit and single-use tickets",
            PaymentVisibility::OnchainWallet=>"Public blockchain",PaymentVisibility::AccountBilled{..}=>"Provider account history"
        }.into()),
    ]
}
pub fn price(m:&CatalogModelEntry)->String{
    match m.pricing.as_ref().and_then(|p|p.input_usd_per_mtok.zip(p.output_usd_per_mtok)){
        Some((0.,0.))=>"Catalog rate $0 · provider limits apply".into(),
        Some((a,b))=>format!("${a} in · ${b} out per million tokens"),
        _=>"Price unavailable".into()
    }
}
#[derive(Clone,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Options {
    pub tor:BTreeSet<Route>,
    pub spend:SpendPolicy,
    pub zdr:BTreeSet<Route>,
    pub attribution:BTreeSet<Route>,
    pub near_signature:bool,pub near_pq:bool,
    pub chutes_enclave:bool,pub venice_all:bool,
    pub prime_gateway:bool,pub engy_proof:bool,pub regions:Vec<String>,
    pub openrouter_hosts:Vec<String>,pub pearl:PearlResidency,
    pub defaults:BTreeMap<Route,String>,
}
impl Default for Options{
    fn default()->Self{
        use Route::*;
        Self{tor:routes().filter(|r|!matches!(r,Near|PrimeInference|Pearl|OrbioIncognito|OrbioGateway|Antseed|OpenGradientVerified|OpenGradientPrivate)).collect(),
            spend:SpendPolicy::default(),zdr:BTreeSet::from([Engy,Surplus]),attribution:BTreeSet::new(),
            near_signature:false,near_pq:false,chutes_enclave:false,venice_all:false,prime_gateway:true,
            engy_proof:false,regions:vec![],openrouter_hosts:vec![],pearl:PearlResidency::Global,defaults:BTreeMap::new()}
    }
}
pub struct Cloud{
    pub tor:crate::tor::Tor,
    pub proofs:crate::proofs::Checks,
    pub discovery:crate::remote_models::Discovery,
    pub keys:BTreeMap<Route,Arc<Zeroizing<String>>>,
    pub ledger:SpendLedger,
    pub waiting:BTreeMap<String,std::rc::Rc<super::cloud_chat::Prepared>>,
}
impl Cloud{
    pub fn open(root:&Path)->Self{
        Self{tor:crate::tor::Tor::new(root),proofs:Default::default(),discovery:Default::default(),keys:BTreeMap::new(),waiting:Default::default(),ledger:SpendLedger::open(Some(root.join("spending.json")),5000)}
    }
}
impl Settings{
    pub fn destination(&self,r:Route)->String{
        cloak_door::compat_prepare_request(r,&self.transport(r),"/models","GET",None).ok()
            .and_then(|p|url::Url::parse(&p.url).ok()?.host_str().map(str::to_owned)).unwrap_or_else(||r.destination_host().to_string())
    }
    pub fn transport(&self,r:Route)->CloudRouteSettings{
        use Route::*;
        let o=&self.cloud;
        let tor=self.require_tor(r);
        let mut s=CloudRouteSettings{security_profile:self.effective(),spend_policy:o.spend.clone(),
            near_tor:tor,prime_tor:tor,token_tor:tor,pearl_tor:tor,orbio_tor:tor,..Default::default()};
        match r{
            Near=>{s.near_require_signature=o.near_signature;s.near_require_pq=o.near_pq;}
            Venice=>s.venice_all_tiers=o.venice_all,
            Surplus=>s.surplus_require_zdr=o.zdr.contains(&r),
            PrimeInference=>s.prime_show_gateway_models=o.prime_gateway,
            OpenRouter=>{
                s.openrouter_require_zdr=o.zdr.contains(&r);
                s.openrouter_allowed_hosts=o.openrouter_hosts.clone();
                s.openrouter_attribution=o.attribution.contains(&r);
            }
            Malibu=>s.malibu_attribution=o.attribution.contains(&r),
            Engy=>{s.engy_require_zdr=o.zdr.contains(&r);s.engy_allowed_regions=o.regions.clone();s.engy_request_toploc=o.engy_proof;}
            Chutes=>s.chutes_e2ee_enabled=o.chutes_enclave,
            Pearl=>s.pearl_residency=o.pearl,
            _=>{}
        }
        s
    }
    pub fn available_models(&self,r:Route)->impl Iterator<Item=&CatalogModelEntry>{
        let rows=self.listings.get(&r).map_or_else(||CATALOG.models.as_slice(),|l|l.entries.as_slice());
        let id=&provider(r).id;
        rows.iter().filter(move|m|&m.provider_id==id&&(r!=Route::PrimeInference||self.cloud.prime_gateway||m.gateway.is_none()))
    }
    pub fn model_for(&self,r:Route)->Option<&CatalogModelEntry>{
        let id=self.cloud.defaults.get(&r).or_else(||models(r).next().map(|m|&m.upstream_model_id))?;
        self.available_models(r).find(|m|&m.upstream_model_id==id&&m.pricing.is_some())
    }
}
impl Desk{
    pub fn route_issue(&self,r:Route)->Option<&'static str>{
        self.connection_issue(r).or_else(||(r!=Route::Local&&self.prefs.model_for(r).is_none()).then_some("Choose a model with published prices."))
    }
    pub fn connection_issue(&self,r:Route)->Option<&'static str>{
        use Route::*;
        if r==Local{return None;}
        if self.prefs.offline{return Some("Strict offline is on.");}
        if !self.prefs.effective().allows_route(r){
            return Some(if self.prefs.effective()==SecurityProfile::AnonCloud{"Tor only permits zkAPI."}else{"Local only is on."});
        }
        if !provider(r).supported_platforms.supports(PlatformKind::current()){return Some("Unavailable on this platform.");}
        let o=&self.prefs.cloud;
        let action=match r{
            Tempo=>"Requires the isolated Tempo wallet and deposit service.",
            Zkapi=>"Requires a sealed guest, Tor and a funded ticket.",
            Antseed=>"Requires the local buyer and its deposit.",
            OpenGradientVerified=>"Requires a separate wallet and a signed payment.",
            OpenGradientPrivate=>"Requires the confidential relay client and a connected account.",
            OrbioIncognito|OrbioGateway=>"Requires Orbio sign-in and a current session.",
            Chutes if o.chutes_enclave=>"Requires an attested Chutes session. Standard HTTPS is off.",
            Surplus=>"Requires the isolated sender and an account or wallet.",
            Near|Phala if crate::remote_models::helper("near/cloak-near").is_err()=>"Verification helper missing.",
            Venice if crate::remote_models::helper("sender/cloak-sender").is_err()=>"The isolated sender is missing.",
            _ if self.connection(r).is_none()=>"Requires a running Cloak Tor connection.",
            _ if !self.cloud.keys.contains_key(&r)=>"Add a session key.",
            _=>return None,
        };
        Some(action)
    }
}

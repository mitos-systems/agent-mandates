use crate::*;

use std::collections::{BTreeMap, BTreeSet};

/// Host-produced authority snapshot, loaded inside its transaction/dispatch
/// serialization boundary. Unknown freshness is represented by `fresh = false`.
/// Never deserialize this from a remote command or model result.
#[derive(Clone, Debug)]
pub struct AuthoritySnapshot {
    pub fresh: bool,
    pub principals: BTreeMap<PrincipalRef, IssuanceAuthority>,
}

/// Current issuance version and authorized issuers for one principal.
#[derive(Clone, Debug)]
pub struct IssuanceAuthority {
    pub version: Version,
    pub issuers: BTreeSet<CallerId>,
}

impl AuthoritySnapshot {
    pub(crate) fn can_issue(&self, principal: &PrincipalRef, caller: &CallerId) -> bool {
        self.fresh
            && self
                .principals
                .get(principal)
                .is_some_and(|a| a.issuers.contains(caller))
    }

    pub(crate) fn current(&self, mandate: &ExecutionMandate) -> bool {
        self.fresh
            && self.principals.get(&mandate.principal).is_some_and(|a| {
                a.version == mandate.issuance_version
                    && (mandate.parent.is_some() || a.issuers.contains(&mandate.issuer))
            })
    }
}

impl AuthoritySnapshot {
    /// Describe one principal and issuer from freshly verified host data.
    /// Use the full struct for multiple principals or unknown freshness.
    pub fn fresh_single(
        principal: impl Into<PrincipalRef>,
        issuer: impl Into<CallerId>,
        version: Version,
    ) -> Self {
        Self {
            fresh: true,
            principals: BTreeMap::from([(
                principal.into(),
                IssuanceAuthority {
                    version,
                    issuers: BTreeSet::from([issuer.into()]),
                },
            )]),
        }
    }
}

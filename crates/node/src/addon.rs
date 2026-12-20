//! docs/spec/runtime/addon.yaml, Native
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use napi_derive::napi;

#[napi(js_name = "bindingContractId")]
#[must_use]
pub fn binding_contract_id() -> String {
    storage::CURRENT_STORAGE_BINDING_CONTRACT_ID.to_owned()
}

#[napi(js_name = "contractId")]
#[must_use]
pub fn contract_id() -> String {
    storage::CURRENT_WIRE_CONTRACT_ID.to_owned()
}

/// docs/spec/sync/driver.yaml, Early
#[napi]
#[must_use]
pub fn dial(deployment: String, header: Option<String>) -> Option<Vec<String>> {
    kernel::dial(&deployment, header).map(|(url, header)| vec![url, header])
}

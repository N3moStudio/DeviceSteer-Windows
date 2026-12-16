# Local idevice patch

Source is the [idevice crate at 49e95846aede47a819177fcd51fcfbf92f1087a1](https://github.com/jkcoxson/idevice/tree/49e95846aede47a819177fcd51fcfbf92f1087a1/idevice) by Jackson Coxson, under the [MIT license](LICENSE.txt). README.md is a copy of the repository README so the crate can build independently. The original upstream version number remains in Cargo.toml for attribution.

Only Cargo.toml and src/ca.rs differ from the upstream crate source and manifest. DeviceSteer builds the feature subset specified in the workspace manifest. The patch updates rsa to 0.10 and x509-cert to 0.3.1 to resolve RUSTSEC-2023-0071. The certificate profile keeps the old pairing extensions and validity period, uses the updated key and signature APIs, and removes unused dependencies from the pairing feature. Other feature combinations are outside the scope of this patch.

For a future update, compare this directory to the pinned crate before rebasing. Return to an unmodified upstream dependency once the fixes are available. Repeat the dependency audit, compare signatures and certificate fields with generated test keys and verify real USB and Wi-Fi pairing. Never put a real pairing record in a fixture.

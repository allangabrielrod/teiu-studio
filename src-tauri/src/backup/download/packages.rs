//! The archives the app can download, pinned. Each SHA-256 was taken when the
//! version was added: PostgreSQL's from the digests of the release the archive
//! belongs to, MySQL's from archives whose OpenPGP signature was checked against
//! the key of MySQL's release engineering (B7B3B788A8D3785C). See
//! docs/architecture.md before changing any of them.

use super::{Kind, Package};

const fn postgres(
    platform: &'static str,
    major: u32,
    version: &'static str,
    size: u64,
    sha256: &'static str,
) -> Package {
    Package {
        kind: Kind::Postgres,
        platform,
        major,
        version,
        archive: "",
        size,
        sha256,
    }
}

const fn mysql(
    platform: &'static str,
    major: u32,
    version: &'static str,
    archive: &'static str,
    size: u64,
    sha256: &'static str,
) -> Package {
    Package {
        kind: Kind::Mysql,
        platform,
        major,
        version,
        archive,
        size,
        sha256,
    }
}

#[rustfmt::skip]
pub(super) const PACKAGES: &[Package] = &[
    postgres("aarch64-apple-darwin", 14, "14.25.0", 27517046, "35e191e6a20a86f9eb2a1b9d091ba0b6b5cad51fcbf5627080055194b1418871"),
    postgres("aarch64-unknown-linux-gnu", 14, "14.25.0", 29659140, "c18314d8ff6f44b7b2f2558bd4faec70026d396e04722e8b97f9178ace0ad45c"),
    postgres("x86_64-apple-darwin", 14, "14.25.0", 27931984, "ddb521888f8a3868d4ec48b23d07f936acec1a7109d891ef10ed9b19a8742116"),
    postgres("x86_64-pc-windows-msvc", 14, "14.25.0", 86395917, "5545e016cc4d88d56595434bd54c1b3492c3cd12231ac0caa50cdf7548481859"),
    postgres("x86_64-unknown-linux-gnu", 14, "14.25.0", 30082078, "1eec1ed02ee719ba18ebcfbcb536eea76fa543c0f21b1e5cc4c9b089bd7e44bb"),
    postgres("aarch64-apple-darwin", 15, "15.20.0", 36964569, "b4f28bbbcb5f195df3f84b5ad9ab8ee60d0fab44e60fdf4b1036f0c7e1451a79"),
    postgres("aarch64-unknown-linux-gnu", 15, "15.20.0", 38283026, "e53127a4c665c2a9e3f4c4d32cb01cb23d393706e2a86b7151d570e9d55d17cb"),
    postgres("x86_64-apple-darwin", 15, "15.20.0", 37556452, "271f3cd94dedd576a6c4a48bb8da02382cffcca3f8112984facf79596aaaf68a"),
    postgres("x86_64-pc-windows-msvc", 15, "15.20.0", 84342197, "a5f192b45d51d4ff59f33ca1549e6a7e0b8c2727c5e87f01163755c572459c19"),
    postgres("x86_64-unknown-linux-gnu", 15, "15.20.0", 38821617, "2eec5422941fc12339d86c18542753a6b3ca6822149b18d036a05717d5f58e26"),
    postgres("aarch64-apple-darwin", 16, "16.16.0", 89018605, "b7f002d554cd8a916d189e24b8f885d088b7909bb6d2de092f82c10274cb8251"),
    postgres("aarch64-pc-windows-msvc", 16, "16.16.0", 47471093, "b4e87e4c2a3b9c3e375e2bbd67527791561321aeb4006e91852c8f9ada006870"),
    postgres("aarch64-unknown-linux-gnu", 16, "16.16.0", 38844516, "05f13472e1da9df11e801fc7b1ad92408ba02fb6af7f7cbaffd346934a5e5b0a"),
    postgres("x86_64-apple-darwin", 16, "16.16.0", 92163354, "6bcc3f98c76fdb4b52bf4e59781308ea996058941566579a0961b3a25626b6bb"),
    postgres("x86_64-pc-windows-msvc", 16, "16.16.0", 48702594, "4557b8251bb967c1c09eab57439fb2f1179d35c70debfc692fe637bb08d2f20c"),
    postgres("x86_64-unknown-linux-gnu", 16, "16.16.0", 39431025, "f668fbc685cdcb71d6a82f57035bed7d97b059e2d8a1d3adf317ec36c5e861d2"),
    postgres("aarch64-apple-darwin", 17, "17.12.0", 90196480, "2f752033b208f9a6a12ef64a9ee23bf19149cff160841980db1e221bf7d24809"),
    postgres("aarch64-pc-windows-msvc", 17, "17.12.0", 48139585, "65de60f8b27d64266483f1f34d49ea69d207984f7485210f110a3f75abdbfda1"),
    postgres("aarch64-unknown-linux-gnu", 17, "17.12.0", 39514574, "9b3ca376cbdecb297711f9b09bfe834ae0f7c231042de58b7cb4bb2c0a526301"),
    postgres("x86_64-apple-darwin", 17, "17.12.0", 93377231, "34ba0eca0f15776b4ab9a07b2decc6fb0b1910a57870ad7d7dacb7399b43c9bd"),
    postgres("x86_64-pc-windows-msvc", 17, "17.12.0", 49402184, "11c843939c303aceb70ad79d4c3c27da4b7dec2ffb2d5022ec8edd501517b21b"),
    postgres("x86_64-unknown-linux-gnu", 17, "17.12.0", 40118562, "af316b6e42266ec0a153bdc9194e0b1b5f12c9ce4f0b13d9a96dfca77d9aaecc"),
    postgres("aarch64-apple-darwin", 18, "18.7.0", 88965986, "86456c0ed99d2466524eaa074db6580cf7d748b91042e252c83eaca9a9d216e7"),
    postgres("aarch64-pc-windows-msvc", 18, "18.7.0", 48504439, "6226f348f07bd6d9b9928aab53ce3c694fde769633ebd805488866949adc562f"),
    postgres("aarch64-unknown-linux-gnu", 18, "18.7.0", 39931153, "6fcf45163aa044fe58597885b0e27c4b1614c53ad088d4d0ebbbfdf5df510eaf"),
    postgres("x86_64-apple-darwin", 18, "18.7.0", 92187545, "9cd649259d6bf4af60a235e772c83853df215b63f4c1967c2eed7f9376aefb89"),
    postgres("x86_64-pc-windows-msvc", 18, "18.7.0", 49777647, "6e054adb854dbed1f78f9933a1c65737d85a47d2446ce0e9b5f055fb3794fe5c"),
    postgres("x86_64-unknown-linux-gnu", 18, "18.7.0", 40530262, "53ca01952cb581145e4fb16b6b3b675da345a82879f350707b9f65863a0642f4"),
    postgres("aarch64-apple-darwin", 19, "19.0.0", 89923330, "3165a453906bb345f54e189f65db828a76d60e7696191afd26fca6dc73ba51a4"),
    postgres("aarch64-pc-windows-msvc", 19, "19.0.0", 48767421, "4ffd0a62fd2f073e77bbc4640e13175e3048d2e926554d1fd0a586c4a644c0d1"),
    postgres("aarch64-unknown-linux-gnu", 19, "19.0.0", 40317755, "256ae47d0e9e0e6e22586643e10ed554b54d5679b6f401ef63d09a0fbc3368d2"),
    postgres("x86_64-apple-darwin", 19, "19.0.0", 93170556, "f255a9c1a3489b4125794c7d2221ff6d82466d5da24876a3a9655c5a596e2efd"),
    postgres("x86_64-pc-windows-msvc", 19, "19.0.0", 50066270, "2cf7918634790e9443ef4edb5ea47006e2fcbaa659e88e74c0dae63cdcf9d19b"),
    postgres("x86_64-unknown-linux-gnu", 19, "19.0.0", 40942674, "ec7044fb9e2f1126383a869e463c8028d403d161c6a4a88501f43ca64112b623"),
    mysql("aarch64-unknown-linux-gnu", 8, "8.4.13.1", "linux-glibc2.28-aarch64.tar.xz", 823816924, "ac92df293a881d88e01402e16a1d512cde8f22fbb087ecf2a2a610355e04dc03"),
    mysql("x86_64-unknown-linux-gnu", 8, "8.4.13.1", "linux-glibc2.28-x86_64-minimal.tar.xz", 79749324, "88a70ec3dd9b55a79c0767b352022de95ff9b6ba7db439b6a7577544b4dce160"),
    mysql("aarch64-apple-darwin", 8, "8.4.13.1", "macos15-arm64.tar.gz", 165361031, "037e10356421005ad693e62dba823912861f5949facfe7aeca56626d29e01b89"),
    mysql("x86_64-pc-windows-msvc", 8, "8.4.13.1", "winx64.zip", 281355352, "b96b13299bd0e74deaf543ae77d7aea5dac57bfae24ae30902d8899912a43382"),
    mysql("x86_64-apple-darwin", 9, "9.7.4", "macos15-x86_64.tar.gz", 181509239, "4d5e110fe4e8fc87d6a4c30355096914be2606687cb5818a353190764302c26a"),
    mysql("aarch64-unknown-linux-gnu", 9, "9.7.4.1", "linux-glibc2.28-aarch64.tar.xz", 979411956, "4b0a499acb6bc7761ad507f92ea3b0e2d0e2872c23a284f9e8a8586911f9315a"),
    mysql("x86_64-unknown-linux-gnu", 9, "9.7.4.1", "linux-glibc2.28-x86_64-minimal.tar.xz", 88164584, "ff0efe8e5eb17d9f1b59efcac34bb6037c98244e32d61624d1b4eb20f9ea676c"),
    mysql("aarch64-apple-darwin", 9, "9.7.4.1", "macos15-arm64.tar.gz", 174446064, "bc0740b4d46f437209ed36d257dd08109e643ca892f01beeb549f5564f94ff26"),
    mysql("x86_64-pc-windows-msvc", 9, "9.7.4.1", "winx64.zip", 344069278, "1989c9a63674c01b0851523f6eaf21f1f4e233e678858423b5b9b6a24420b546"),
];

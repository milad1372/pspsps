//! `release key PUBLIC_FILE` makes the author's key. `release sign VERSION PUBLIC_FILE FILES...` signs the downloads.
use minisign::{KeyAlgorithm, KeyPair, PublicKeyBox, SecretKeyBox, SignatureBox};
use std::error::Error;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

fn key_file() -> Result<PathBuf, Box<dyn Error>> {
    if let Some(file) = std::env::var_os("PSPSPS_KEY") {
        return Ok(file.into());
    }
    let home = std::env::var_os("HOME").or(std::env::var_os("USERPROFILE")).ok_or("No home folder was found.")?;
    Ok(Path::new(&home).join(".pspsps-release.key"))
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

fn make_key(public: &str) -> Result<(), Box<dyn Error>> {
    let secret = key_file()?;
    if secret.exists() {
        return Err(format!("You already have a key in {}. A new one would lock out everyone who has Pspsps now.", secret.display()).into());
    }
    println!("Choose a password for the key. You need it for every release, and nobody can recover it.");
    let KeyPair { pk, sk } = KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, None)?;
    write_private(&secret, &sk.to_box(Some("The secret key that signs Pspsps"))?.to_string())?;
    fs::write(public, pk.to_box()?.to_string())?;
    println!("\nThe secret key is in {}.", secret.display());
    println!("Keep a copy of it and its password somewhere safe, such as a password manager. Never put it on GitHub.");
    println!("The public half is in {public}. Commit that file.");
    Ok(())
}

fn sign(version: &str, public: &str, files: &[String]) -> Result<(), Box<dyn Error>> {
    let pk = PublicKeyBox::from_string(&fs::read_to_string(public)?)?.into_public_key()?;
    let file = key_file()?;
    let secret = fs::read_to_string(&file).map_err(|e| format!("The key {} can't be read. {e}", file.display()))?;
    let sk = SecretKeyBox::from_string(&secret)?.into_secret_key(None)?;
    for path in files {
        let name = Path::new(path).file_name().and_then(|n| n.to_str()).ok_or("A file has a strange name.")?;
        let (data, comment) = (fs::read(path)?, format!("pspsps {version} {name}"));
        let signature = minisign::sign(Some(&pk), &sk, Cursor::new(&data), Some(&comment), Some("Signature of Pspsps"))?.into_string();
        // As the app will check it.
        minisign::verify(&pk, &SignatureBox::from_string(&signature)?, Cursor::new(&data), true, false, false)?;
        fs::write(format!("{path}.minisig"), signature)?;
        println!("Signed {name}");
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["key", public] => make_key(public),
        ["sign", version, public, _, ..] => sign(version, public, &args[3..]),
        _ => Err("Use: release key PUBLIC_FILE, or release sign VERSION PUBLIC_FILE FILES...".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

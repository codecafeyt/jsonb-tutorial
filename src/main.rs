// Objetivo: Reinventar o JSONB ou Protobuf usando Rust.
// Primeira implementação será mais simples e depois vamos aprimorar.

use crate::jsonb_1::Jsonb;
use serde_json::Value;
use std::string::FromUtf8Error;
use thiserror::Error;

pub mod jsonb_1;

fn main() {
    let json = r#"{"name":"John Doe","age":30,"is_student":false,"grades":[85.5],"address":{"street":"123 Main St","city":"Anytown"}}"#;

    let jsonb: Jsonb = serde_json::from_str::<Value>(json).unwrap().into();
    let mut writer = Vec::new();
    let written = jsonb.write(&mut writer).unwrap();
    println!(
        "Serialized JSONB in {written} bytes: {:?}",
        writer.iter().map(|b| format!("{:02x}", b)).collect::<Vec<_>>()
    );

    let mut reader = &writer[..];
    let read_jsonb = Jsonb::read(&mut reader).unwrap();
    println!("Deserialized JSONB: {:?}", read_jsonb);
}

pub type JsonbWriteResult<T> = Result<T, JsonbWriteError>;

#[derive(Debug, Error)]
pub enum JsonbWriteError {
    #[error("IO Error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid number: {0}")]
    InvalidNumber(String),
}

pub type JsonbReadResult<T> = Result<T, JsonbReadError>;

#[derive(Debug, Error)]
pub enum JsonbReadError {
    #[error("IO Error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Expected {0} bytes, found {1}")]
    UnexpectedEof(usize, usize),

    #[error("Unexpected magic number: {0:?}")]
    UnexpectedMagicNumber([u8; 2]),

    #[error("Invalid number: {0}")]
    InvalidNumber(String),

    #[error("Unknown type: {0}")]
    UnknownType(u8),

    #[error("Invalid UTF-8 sequence: {0}")]
    InvalidUtf8(#[from] FromUtf8Error),
}

use crate::{JsonbReadError, JsonbReadResult, JsonbWriteError, JsonbWriteResult};
use serde_json::{Number, Value};
use std::io::Write;

const MAGIC_NUMBER: [u8; 2] = [0xc0, 0x01];
const NULL_TAG: u8 = 0x00;
const BOOL_TRUE_TAG: u8 = 0x11;
const BOOL_FALSE_TAG: u8 = 0x10;
const NUMBER_INT_TAG: u8 = 0x20;
const NUMBER_UINT_TAG: u8 = 0x21;
const NUMBER_FLOAT_TAG: u8 = 0x30;
const STRING_TAG: u8 = 0x40;
const ARRAY_TAG: u8 = 0x50;
const OBJECT_TAG: u8 = 0x60;

#[derive(Debug, Clone, PartialEq)]
pub struct Jsonb {
    inner: Value,
}

impl Jsonb {
    pub fn into_inner(self) -> Value {
        self.inner
    }
}

impl From<Value> for Jsonb {
    fn from(value: Value) -> Self {
        Jsonb { inner: value }
    }
}

impl AsRef<Value> for Jsonb {
    fn as_ref(&self) -> &Value {
        &self.inner
    }
}

impl Jsonb {
    pub fn write<W>(&self, writer: &mut W) -> JsonbWriteResult<usize>
    where
        W: Write,
    {
        // Escreve o cabeçalho do arquivo JSONB
        // Magic number identifica o formato, versão permite evolução futura
        let mut count = writer.write(&MAGIC_NUMBER)?;

        // Escreve o valor JSON principal recursivamente
        count += Self::write_value(&self.inner, writer)?;
        Ok(count)
    }

    fn write_value<W>(json: &Value, writer: &mut W) -> JsonbWriteResult<usize>
    where
        W: Write,
    {
        // Cada tipo JSON tem um byte identificador (tag) seguido dos dados
        match json {
            // null: apenas o tag (1 byte total)
            Value::Null => Ok(writer.write(&[NULL_TAG])?),

            // boolean: tag específico para true/false (1 byte total)
            Value::Bool(b) => {
                if *b {
                    Ok(writer.write(&[BOOL_TRUE_TAG])?)
                } else {
                    Ok(writer.write(&[BOOL_FALSE_TAG])?)
                }
            },

            // number: tag + dados codificados de forma eficiente
            Value::Number(n) => Self::write_json_number(n, writer),

            // string: tag + tamanho + bytes UTF-8
            Value::String(s) => {
                let mut written = writer.write(&[STRING_TAG])?;
                written += Self::write_string(s, writer)?;
                Ok(written)
            },

            // array: tag + quantidade de elementos + elementos recursivamente
            Value::Array(a) => {
                let mut written = writer.write(&[ARRAY_TAG])?;
                written += Self::write_u128(a.len() as u128, writer)?;

                // Cada elemento do array é serializado recursivamente
                for item in a {
                    written += Self::write_value(item, writer)?;
                }

                Ok(written)
            },

            // object: tag + quantidade de pares + (chave + valor) repetidamente
            Value::Object(o) => {
                let mut written = writer.write(&[OBJECT_TAG])?;
                written += Self::write_u128(o.len() as u128, writer)?;

                // Cada par chave-valor é serializado: primeiro a chave, depois o valor
                for (key, value) in o {
                    written += Self::write_string(key, writer)?;
                    written += Self::write_value(value, writer)?;
                }

                Ok(written)
            },
        }
    }

    fn write_json_number<W>(n: &Number, writer: &mut W) -> JsonbWriteResult<usize>
    where
        W: Write,
    {
        let mut written = 0;

        // Tentamos diferentes tipos de números em ordem de prioridade
        // Inteiros de 64 bits têm prioridade sobre 128 bits por eficiência
        if let Some(i) = n.as_i64() {
            written += writer.write(&[NUMBER_INT_TAG])?;
            // Conversão para u128 preserva bits, mas pode causar problemas com negativos
            written += Self::write_u128(i as u128, writer)?;
        } else if let Some(u) = n.as_u64() {
            written += writer.write(&[NUMBER_UINT_TAG])?;
            written += Self::write_u128(u as u128, writer)?;
        } else if let Some(i) = n.as_i128() {
            written += writer.write(&[NUMBER_INT_TAG])?;
            // PROBLEMA: cast de i128 para u128 não preserva sinal corretamente!
            written += Self::write_u128(i as u128, writer)?;
        } else if let Some(u) = n.as_u128() {
            written += writer.write(&[NUMBER_UINT_TAG])?;
            written += Self::write_u128(u, writer)?;
        } else if let Some(f) = n.as_f64() {
            written += writer.write(&[NUMBER_FLOAT_TAG])?;
            // Float64 sempre ocupa 8 bytes em formato IEEE 754 big-endian
            written += writer.write(&f.to_be_bytes())?;
        } else {
            // Caso não consigamos converter o número para nenhum tipo conhecido
            return Err(JsonbWriteError::InvalidNumber(n.to_string()));
        }
        Ok(written)
    }

    fn write_u128<W>(value: u128, writer: &mut W) -> JsonbWriteResult<usize>
    where
        W: Write,
    {
        // Números de 0 a 127 cabem em um único byte (bit mais significativo = 0)
        if value < 0x80 {
            // Por exemplo, o valor 5 será armazenado como 0b00000101 (0x05), o valor 127 como 0b01111111 (0x7f)
            return Ok(writer.write(&[value as u8])?);
        }

        // Para valores >= 128, usamos codificação de tamanho variável:
        // 1º byte: 0x80 | tamanho_dos_dados
        // próximos bytes: os dados em big-endian
        let value = value.to_be_bytes(); // Converte para array de 16 bytes em big-endian
        let mut start_index = 0;

        // Maior problema com essa implementação é que números negativos comuns ficarão com 16 bytes (-1 por exemplo)

        // Encontra o primeiro byte não-zero para descobrir quantos bytes realmente precisamos
        for byte in &value {
            if *byte != 0 {
                break; // Para no primeiro byte significativo
            }
            start_index += 1; // Pula bytes zero à esquerda
        }

        // Calcula quantos bytes são necessários para representar o número
        // Exemplo: para 256 (0x0100), start_index=14, size=16-14=2 bytes
        let size = (value.len() - start_index) as u8;

        // Escreve o byte de controle: bit 7 = 1, bits 0-6 = tamanho
        // Exemplo: tamanho 2 vira 0x82 (0b10000010)
        let mut written = writer.write(&[0x80 | size])?;

        // Escreve apenas os bytes significativos (sem zeros à esquerda)
        written += writer.write(&value[start_index..])?;
        Ok(written)
    }

    fn write_string<W>(value: &str, writer: &mut W) -> JsonbWriteResult<usize>
    where
        W: Write,
    {
        // Primeiro escreve o tamanho da string em bytes (não caracteres!)
        // Importante: UTF-8 pode ter caracteres de 1-4 bytes
        let mut written = Self::write_u128(value.len() as u128, writer)?;

        // Depois escreve os bytes da string em UTF-8
        written += writer.write(value.as_bytes())?;
        Ok(written)
    }
}

impl Jsonb {
    pub fn read(reader: &mut &[u8]) -> JsonbReadResult<Self> {
        // Verifica se temos pelo menos 2 bytes para o magic number
        Self::ensure_capacity(reader, 2)?;

        // Valida o magic number para garantir que é um arquivo JSONB válido
        // Se não bater, pode ser arquivo corrompido ou formato diferente
        if reader[0] != MAGIC_NUMBER[0] || reader[1] != MAGIC_NUMBER[1] {
            return Err(JsonbReadError::UnexpectedMagicNumber([reader[0], reader[1]]));
        }

        // Avança o ponteiro do reader para pular o magic number
        *reader = &reader[2..];

        // Lê o valor principal recursivamente
        Self::read_value(reader)
    }

    fn read_value(reader: &mut &[u8]) -> JsonbReadResult<Self> {
        // Todo valor JSONB começa com um byte identificador (tag)
        Self::ensure_capacity(reader, 1)?;
        let column_type = reader[0];
        *reader = &reader[1..]; // Avança para os dados

        // Reconstrói o valor JSON baseado no tag lido
        match column_type {
            // Tipos simples: apenas o tag, sem dados extras
            NULL_TAG => Ok(Value::Null.into()),
            BOOL_TRUE_TAG => Ok(Value::Bool(true).into()),
            BOOL_FALSE_TAG => Ok(Value::Bool(false).into()),

            // Números inteiros: tag + dados codificados em formato variável
            NUMBER_INT_TAG => {
                let number = Self::read_u128(reader)? as i128;
                // Tenta converter de volta para Number do serde_json
                let number = Number::from_i128(number).ok_or(JsonbReadError::InvalidNumber(number.to_string()))?;
                Ok(Value::Number(number).into())
            },
            NUMBER_UINT_TAG => {
                let number = Self::read_u128(reader)?;
                let number = Number::from_u128(number).ok_or(JsonbReadError::InvalidNumber(number.to_string()))?;
                Ok(Value::Number(number).into())
            },

            // Números de ponto flutuante: tag + 8 bytes IEEE 754
            NUMBER_FLOAT_TAG => {
                Self::ensure_capacity(reader, 8)?;

                // Lê exatamente 8 bytes para o f64
                let mut bytes = [0u8; 8];
                bytes[..8].copy_from_slice(&reader[..8]);
                *reader = &reader[8..];

                // Converte de big-endian para f64 nativo
                let number = f64::from_be_bytes(bytes);
                let number = Number::from_f64(number).ok_or(JsonbReadError::InvalidNumber(number.to_string()))?;

                Ok(Value::Number(number).into())
            },

            // String: tag + tamanho + bytes UTF-8
            STRING_TAG => {
                let string = Self::read_string(reader)?;
                Ok(Value::String(string).into())
            },

            // Array: tag + quantidade + elementos recursivamente
            ARRAY_TAG => {
                let length = Self::read_usize(reader)?;
                let mut array = Vec::with_capacity(length); // Pre-aloca para eficiência

                // Lê cada elemento do array recursivamente
                for _ in 0..length {
                    array.push(Self::read_value(reader)?.into_inner());
                }
                Ok(Value::Array(array).into())
            },

            // Object: tag + quantidade + pares (chave, valor) recursivamente
            OBJECT_TAG => {
                let length = Self::read_usize(reader)?;
                let mut object = serde_json::Map::with_capacity(length);

                // Lê cada par chave-valor do objeto
                for _ in 0..length {
                    let key = Self::read_string(reader)?; // Chave sempre é string
                    let value = Self::read_value(reader)?; // Valor pode ser qualquer tipo
                    object.insert(key, value.into_inner());
                }
                Ok(Value::Object(object).into())
            },

            // Tag desconhecido: arquivo corrompido ou versão incompatível
            _ => Err(JsonbReadError::UnknownType(column_type)),
        }
    }

    fn ensure_capacity(reader: &mut &[u8], capacity: usize) -> JsonbReadResult<()> {
        // Verifica se temos bytes suficientes antes de tentar ler
        // Evita panic e fornece erro claro sobre EOF inesperado
        if reader.len() < capacity {
            return Err(JsonbReadError::UnexpectedEof(capacity, reader.len()));
        }
        Ok(())
    }

    fn read_u128(reader: &mut &[u8]) -> JsonbReadResult<u128> {
        Self::ensure_capacity(reader, 1)?;
        let first_byte = reader[0];
        *reader = &reader[1..];

        // Bit 7 = 0: valor de um byte (0-127)
        if first_byte < 0x80 {
            Ok(first_byte as u128)
        } else {
            // Bit 7 = 1: valor multi-byte
            // Bits 0-6 indicam quantos bytes seguem (1-16)
            let size = (first_byte & !0x80) as usize; // Remove bit 7 para obter tamanho

            // Validação: tamanho deve ser entre 1 e 16 bytes
            if size == 0 || size > 16 {
                return Err(JsonbReadError::InvalidNumber(format!("Invalid u128 size: {}", size)));
            }

            Self::ensure_capacity(reader, size)?;

            // Reconstrói o u128 colocando os bytes na posição correta
            // Bytes são armazenados em big-endian, então vão para o final do array
            let mut bytes = [0u8; 16];
            let start_index = 16 - size; // Calcula onde colocar os bytes
            bytes[start_index..].copy_from_slice(&reader[..size]);
            *reader = &reader[size..];

            Ok(u128::from_be_bytes(bytes))
        }
    }

    fn read_usize(reader: &mut &[u8]) -> JsonbReadResult<usize> {
        let value = Self::read_u128(reader)?;

        // Verifica overflow: u128 pode ser maior que usize em sistemas 32-bit
        if value > usize::MAX as u128 {
            return Err(JsonbReadError::InvalidNumber(format!(
                "Value {} exceeds usize maximum",
                value
            )));
        }
        Ok(value as usize)
    }

    fn read_string(reader: &mut &[u8]) -> JsonbReadResult<String> {
        // Lê o tamanho da string em bytes
        let length = Self::read_usize(reader)?;

        // Verifica se temos bytes suficientes para a string
        Self::ensure_capacity(reader, length)?;

        // Extrai os bytes da string
        let str_bytes = &reader[..length];
        *reader = &reader[length..];

        // Converte de bytes UTF-8 para String
        // Pode falhar se os bytes não forem UTF-8 válido
        Ok(String::from_utf8(str_bytes.to_vec())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_small_numbers() {
        // Números de 0 a 127 são codificados em um único byte
        // O número 1 vira 0x01, o número 127 vira 0x7f

        let mut buffer = Vec::new();
        let jsonb = Jsonb::from(json!(1u64));
        jsonb.write(&mut buffer).unwrap();

        // Buffer esperado: [magic_number, tag_uint, valor]
        // 0xc0, 0x01 (magic), 0x20 (NUMBER_INT_TAG), 0x01 (valor 1)
        assert_eq!(buffer, vec![0xc0, 0x01, 0x20, 0x01]);

        // Testando o número 127
        buffer.clear();
        let jsonb = Jsonb::from(json!(127u64));
        jsonb.write(&mut buffer).unwrap();

        // 0xc0, 0x01 (magic), 0x20 (NUMBER_INT_TAG), 0x7f (valor 127)
        assert_eq!(buffer, vec![0xc0, 0x01, 0x20, 0x7f]);
    }

    #[test]
    fn test_large_numbers() {
        // Números >= 128 precisam de múltiplos bytes
        // O número 128 vira 0x81, 0x80 (1 byte de tamanho + valor)

        let mut buffer = Vec::new();
        let jsonb = Jsonb::from(json!(128u64));
        jsonb.write(&mut buffer).unwrap();

        // Buffer esperado:
        // 0xc0, 0x01 (magic)
        // 0x20 (NUMBER_INT_TAG)
        // 0x81 (bit 0x80 + tamanho 1)
        // 0x80 (valor 128)
        assert_eq!(buffer, vec![0xc0, 0x01, 0x20, 0x81, 0x80]);

        // Testando o número 256 (precisa de 2 bytes)
        buffer.clear();
        let jsonb = Jsonb::from(json!(256u64));
        jsonb.write(&mut buffer).unwrap();

        // 0xc0, 0x01 (magic)
        // 0x20 (NUMBER_INT_TAG)
        // 0x82 (bit 0x80 + tamanho 2)
        // 0x01, 0x00 (valor 256 em big-endian)
        assert_eq!(buffer, vec![0xc0, 0x01, 0x20, 0x82, 0x01, 0x00]);
    }

    #[test]
    fn test_string_utf8() {
        // String "olá" tem 4 bytes em UTF-8 (não 3 caracteres!)
        // 'o' = 0x6f, 'l' = 0x6c, 'á' = 0xc3, 0xa1 (2 bytes)

        let mut buffer = Vec::new();
        let jsonb = Jsonb::from(json!("olá"));
        jsonb.write(&mut buffer).unwrap();

        // Buffer esperado:
        // 0xc0, 0x01 (magic)
        // 0x40 (STRING_TAG)
        // 0x04 (tamanho da string: 4 bytes)
        // 0x6f, 0x6c, 0xc3, 0xa1 (bytes da string "olá")
        assert_eq!(buffer, vec![0xc0, 0x01, 0x40, 0x04, 0x6f, 0x6c, 0xc3, 0xa1]);

        // Verificando que "olá" realmente tem 4 bytes
        assert_eq!("olá".len(), 4);
        assert_eq!("olá".as_bytes(), &[0x6f, 0x6c, 0xc3, 0xa1]);
    }

    #[test]
    fn test_round_trip() {
        // Teste completo: escrever e ler de volta

        // Testando diferentes tipos de valores
        let casos_teste = vec![
            (json!(null), "null"),
            (json!(true), "boolean true"),
            (json!(false), "boolean false"),
            (json!(42u64), "número pequeno"),
            (json!(128u64), "número grande"),
            (json!("olá"), "string"),
            (json!([1, 2, 3]), "array"),
            (json!({"nome": "João"}), "objeto"),
        ];

        for (valor_original, descricao) in casos_teste {
            let mut buffer = Vec::new();

            // Serializar
            let jsonb = Jsonb::from(valor_original.clone());
            jsonb.write(&mut buffer).unwrap();

            // Deserializar
            let mut reader = &buffer[..];
            let jsonb_lido = Jsonb::read(&mut reader).unwrap();

            // Verificar se são iguais
            assert_eq!(
                jsonb_lido.as_ref(),
                &valor_original,
                "Falha no round-trip para: {}",
                descricao
            );
        }
    }
}

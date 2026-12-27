use value::{Reader, Refusal, Value, Writer as Bytes};

pub fn opt_value(out: &mut Bytes, value: Option<&Value>) {
    out.option(value, &mut |out, value| value.write(out));
}

pub fn read_opt_value(reader: &mut Reader<'_>) -> Result<Option<Value>, Refusal> {
    reader.option(&mut |reader| Value::read(reader))
}

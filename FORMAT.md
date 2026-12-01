# The `.ron` file format, version 1

A `.ron` file stores text together with the **exact millisecond each character
was written**. Timestamps are Unix epoch milliseconds (UTC). A timestamp of `0`
means "unknown" (used for text imported from a plain file).

All numbers are unsigned LEB128 varints unless stated otherwise.

```
offset  size      field
0       3         magic: ASCII "RON"
3       1         version: 0x01
4       varint    N, the number of characters (a newline counts as one)
...     N records, in document order:
          varint  Unicode scalar value of the character
          varint  zigzag(timestamp - previous timestamp)
                  (the "previous timestamp" before the first record is 0)
end-8   8         FNV-1a 64-bit checksum of every preceding byte, little-endian
```

## Notes

- **Document order, not time order.** Records follow the text from start to
  end. If you go back and insert a word in the middle, its characters carry
  later timestamps than their neighbours. Deltas are zigzag-encoded so
  going backwards in time costs nothing extra.
- **Newlines are characters.** A newline record's timestamp is when that line
  break was typed. Line endings are always `\n`.
- **Integrity.** A reader must verify the checksum before trusting the data and
  must reject invalid Unicode scalar values (surrogates, values above
  U+10FFFF), a count larger than the file could hold, and trailing bytes.
- **Size.** Typical typed text costs about 3-4 bytes per character: one byte
  for ASCII plus a one-to-three byte time delta.
- **Versioning.** Readers reject versions they do not know.

## Example

`Hi` typed at 2026-12-01T12:57:44.212Z and `!` 553 ms later:

```
52 4F 4E 01        "RON", version 1
03                 3 characters
48 ...             'H' (0x48), delta from 0 -> the full timestamp
69 00              'i', delta 0
21 ...             '!', delta +553 ms
<8 byte checksum>
```

## Inspecting a file

```
ronsouls dump file.ron     # index, unix ms, ISO time, character
ronsouls export file.ron   # the plain text only
```

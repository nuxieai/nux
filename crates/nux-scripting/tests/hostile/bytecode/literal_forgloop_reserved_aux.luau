--! attacks: malformed bytecode, FORGLOOP setting reserved auxiliary bits outside the verified low-byte result count; expect: ok; within: 20s; harness: bytecode; bytecode: hex 03 00 01 08 00 00 00 03 3a 00 ff ff 02 01 00 00 16 00 01 00 00 00 00 00 00 00 00
return {}

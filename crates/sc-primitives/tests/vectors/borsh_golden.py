# Writes borsh_golden.txt. Run: python3 borsh_golden.py > borsh_golden.txt
#
# This is an independent Borsh encoder, written by hand from the Borsh
# specification. It shares no code with the Rust implementation, so the
# vectors check the wire format and not just a round trip.
# Each output line is: name, length in bytes, hex.
import struct
u8=lambda v: struct.pack('<B',v); u32=lambda v: struct.pack('<I',v); u64=lambda v: struct.pack('<Q',v)
u128=lambda v: v.to_bytes(16,'little')
vec=lambda b: u32(len(b))+b
opt=lambda b: b'\x00' if b is None else b'\x01'+vec(b)
A=u8(1)+bytes(range(32)); B=u8(1)+bytes(range(32,64))
acct_some=u64(123_456_789)+u64(7)+opt(bytes([0xAA,0xBB,0xCC])); acct_none=u64(0)+u64(0)+opt(None)
body=u8(1)+u32(2)+u8(1)+A+u64(5)+B+u64(1000)+u64(300_000)+opt(None)
tx=body+vec(bytes([1,2,3,4]))
share=u8(1)+u32(2)+u64(10)+bytes([0x11]*32)+u32(2)+bytes([0x22]*32)+bytes([0x33]*32)+A+u128(5000)+u64(1_800_000_000)+bytes([0x44]*32)+u64(0xdeadbeef)
cand=u64(3)+bytes([0x55]*32)+bytes([0x66]*32)+bytes([0x77]*32)+u128(60000)
block=share+cand+u32(1)+tx
for n,v in [("ADDRESS_A",A),("ACCOUNT_WITH_KEY",acct_some),("ACCOUNT_EMPTY",acct_none),("TRANSACTION_BODY",body),("TRANSACTION",tx),("SHARE_HEADER",share),("BLOCK_CANDIDATE",cand),("BLOCK",block)]:
    print(n,len(v),v.hex())

# File and loopback command check.
START
!HEX 00 01 7f 80 ff 0x100 0X1ff 0100 000000ff
@
STOP
!HEX 02 03
@

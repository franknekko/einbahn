"""Winziger unverschlüsselter Tunnel (IP in UDP) als Ersatz-VPN für das Testnetz: tunnel.py <tun> <lokal> [<server>]"""
import fcntl, os, select, socket, struct, sys
f = os.open("/dev/net/tun", os.O_RDWR); fcntl.ioctl(f, 0x400454CA, struct.pack("16sH", sys.argv[1].encode(), 0x1001))
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind((sys.argv[2], 51820))
s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1 << 22)
peer = (sys.argv[3], 51820) if len(sys.argv) > 3 else None
while True:
    for r in select.select([f, s], [], [])[0]:
        if r is f:
            d = os.read(f, 2000)
            if peer: s.sendto(d, peer)
        else:
            d, peer2 = s.recvfrom(2000); peer = peer or peer2; os.write(f, d)

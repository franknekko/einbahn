"""Testschwarm: HTTP- und UDP-Tracker, ein Seeder und ein gieriger Leecher (libtorrent), der gern von uns laden würde."""
import hashlib, http.server, json, os, socket, struct, sys, threading, time, urllib.parse
import libtorrent as lt
root, ip = sys.argv[1], "10.9.0.2"
data = f"{root}/seed/Probe"; os.makedirs(data + "/unter", exist_ok=True)
for n, s in [("a.bin", 60_000_001), ("unter/b.bin", 30_000_000), ("leer.txt", 0), ("c.txt", 777)]:
    if not os.path.exists(f"{data}/{n}"): open(f"{data}/{n}", "wb").write(os.urandom(s))
fs = lt.file_storage(); lt.add_files(fs, data)
t = lt.create_torrent(fs, 256 * 1024, flags=lt.create_torrent.v1_only)
t.add_tracker(f"http://{ip}:8000/announce"); t.add_tracker(f"udp://{ip}:8001")
lt.set_piece_hashes(t, f"{root}/seed"); raw = lt.bencode(t.generate())
open(f"{root}/probe.torrent", "wb").write(raw); ti = lt.torrent_info(lt.bdecode(raw))
log = []; PEERS = socket.inet_aton(ip) + struct.pack(">H", 7001) + socket.inet_aton(ip) + struct.pack(">H", 7002)
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        q = dict(urllib.parse.parse_qsl(urllib.parse.urlparse(self.path).query, encoding="latin1"))
        log.append(["http", self.client_address[0], q.get("uploaded"), q.get("left"), q.get("event")])
        b = b"d8:intervali60e5:peers12:" + PEERS + b"e"; self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
threading.Thread(target=http.server.ThreadingHTTPServer((ip, 8000), H).serve_forever, daemon=True).start()
def udp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind((ip, 8001))
    while True:
        d, a = s.recvfrom(2000); act = struct.unpack(">I", d[8:12])[0]
        if act == 0: s.sendto(struct.pack(">I", 0) + d[12:16] + b"abcdefgh", a)
        else:
            log.append(["udp", a[0], str(struct.unpack(">Q", d[72:80])[0]), str(struct.unpack(">Q", d[64:72])[0]), struct.unpack(">I", d[80:84])[0]])
            s.sendto(struct.pack(">I", 1) + d[12:16] + struct.pack(">III", 60, 1, 1) + PEERS, a)
threading.Thread(target=udp, daemon=True).start()
def ses(port, **kw):
    return lt.session({"listen_interfaces": f"{ip}:{port}", "enable_lsd": False, "enable_upnp": False, "enable_natpmp": False, "allow_multiple_connections_per_ip": True,
        "dht_bootstrap_nodes": "", "enable_dht": True, "dht_restrict_routing_ips": False, "dht_restrict_search_ips": False, "dht_enforce_node_id": False, **kw})
seed = ses(7001, upload_rate_limit=int(sys.argv[2])); leech = ses(7002, download_rate_limit=100_000)
hs = seed.add_torrent({"ti": ti, "save_path": f"{root}/seed", "flags": lt.torrent_flags.seed_mode})
hl = leech.add_torrent({"ti": ti, "save_path": f"{root}/leech"})
seed.add_dht_node((ip, 7002)); leech.add_dht_node((ip, 7001)); hl.connect_peer((ip, 7001))
seen = {}
while True:
    for who, h in (("seeder", hs), ("leecher", hl)):
        for p in h.get_peer_info():
            if p.ip[0] != ip:
                e = seen.setdefault(f"{who} sieht {p.ip[0]}", {"inhalte_von_uns": 0, "inhalte_an_uns": 0, "stuecke_angeboten": 0})
                e["inhalte_von_uns"] = max(e["inhalte_von_uns"], p.payload_down_speed, p.total_download if p.total_download > 5000 else 0)
                e["inhalte_an_uns"] = max(e["inhalte_an_uns"], p.total_upload); e["stuecke_angeboten"] = max(e["stuecke_angeboten"], sum(p.pieces))
    json.dump({"peers": seen, "tracker": log}, open(f"{root}/bericht.json", "w"), indent=1); time.sleep(0.2)

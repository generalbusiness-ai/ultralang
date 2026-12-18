"""Build the original weapon sprite atlas. Run with Python 3; no dependencies."""
from pathlib import Path
import struct

W, H = 192, 144
ATLAS = bytearray(W * 4 * H * 3 * 4)
P = {
    'ink': 0x111522, 'dark': 0x262c40, 'steel': 0x46536b,
    'face': 0x667d92, 'edge': 0xa9c0cb, 'black': 0x0a1520,
    'cloth': 0x344648, 'olive': 0x567066, 'light': 0x8aa58d,
    'wood': 0x91624e, 'grain': 0xcb9470, 'cyan': 0x61e5e8,
    'rust': 0xe56031, 'gold': 0xffbd58, 'white': 0xfff3bc,
}


def paint(color, *points):
    pixel = struct.pack('<I', 0xff000000 | P[color])
    pts = [(x + kick[0], y + kick[1]) for x, y in points]
    edges = list(zip(pts, pts[1:] + pts[:1]))
    for y in range(max(0, min(p[1] for p in pts)), min(H, max(p[1] for p in pts))):
        scan = y + .5
        xs = sorted(int(a + (scan-b)*(c-a)/(d-b)) for (a,b),(c,d) in edges
                    if min(b,d) <= scan < max(b,d))
        for a, b in zip(xs[::2], xs[1::2]):
            a, b = max(a, 0), min(b, W)
            if a < b:
                at = ((row * H + y) * W * 4 + frame * W + a) * 4
                ATLAS[at:at+(b-a)*4] = pixel * (b-a)



def hand():
    paint('ink',(95,72),(126,67),(164,102),(192,110),(192,144),(117,144),(89,112))
    paint('cloth',(101,79),(125,75),(155,105),(192,120),(192,144),(121,144),(96,112))
    paint('olive',(105,82),(126,79),(150,105),(127,117),(103,108))
    paint('light',(106,82),(125,80),(135,90),(112,89))
    paint('dark',(131,123),(153,108),(174,121),(155,144),(139,144))
    paint('steel',(137,124),(154,112),(160,115),(144,130))


def pistol():
    paint('ink',(40,45),(62,37),(119,54),(132,71),(124,86),(113,90),(121,115),(99,124),(77,105),(74,80),(41,68))
    paint('steel',(45,46),(64,41),(116,56),(125,68),(109,74),(49,58))
    paint('face',(45,46),(64,41),(116,56),(120,61),(64,47),(49,51))
    paint('edge',(55,45),(65,42),(112,55),(113,57))
    paint('dark',(49,59),(108,75),(124,69),(121,82),(104,87),(49,67))
    paint('ink',(82,82),(104,89),(112,110),(100,114),(83,102))
    paint('black',(42,49),(49,49),(53,61),(43,60))
    paint("cyan",(78,53),(87,55),(90,59),(81,57))



def longgun(rifle):
    paint('ink',(21,39),(46,35),(95,48),(117,50),(143,70),(167,94),(192,107),(192,144),(158,144),(123,107),(96,94),(65,78),(21,57))
    paint('steel',(24,40),(46,37),(106,51),(119,64),(96,70),(27,49))
    paint('edge',(27,41),(46,38),(102,51),(106,54),(48,44))
    paint('dark',(27,50),(95,70),(112,66),(105,79),(89,79),(25,56))
    accent = 'olive' if rifle else 'wood'
    highlight = 'cyan' if rifle else 'grain'
    paint(accent,(72,55),(103,59),(124,73),(118,83),(88,76),(68,66))
    paint(highlight,(73,55),(105,61),(116,69),(103,67),(74,61))
    paint('steel',(114,70),(131,69),(154,91),(136,106),(110,91))
    paint('face',(116,70),(131,70),(147,86),(127,81))
    paint('dark',(135,103),(152,90),(192,114),(192,144),(170,144))
    paint('black',(21,43),(28,42),(31,53),(22,53))
    for i in range(3):
        x = 79 + 8*i
        y = 63 + 3*i
        paint('dark',(x,y),(x+4,y+1),(x+7,y+8),(x+3,y+7))
    if rifle:

        paint("ink",(99,52),(106,43),(117,45),(127,59),(117,65))
        paint("cyan",(107,48),(114,48),(120,55),(112,54))



for row in range(3):
    for frame, kick in enumerate(((0,0),(9,10),(6,7),(3,3))):
        hand()
        pistol() if row == 0 else longgun(row == 2)
        if frame in (1, 2):
            mx, my = (42,53) if row == 0 else (22,48)
            s = 18 if frame == 1 else 9
            paint('rust',(mx-s-6,my-4),(mx-s,my-8),(mx-10,my-6),(mx-15,my-s),
                  (mx-4,my-9),(mx+5,my),(mx-5,my+10),(mx-12,my+5),(mx-s,my+8))
            paint('gold',(mx-s,my-3),(mx-7,my-5),(mx-8,my-12),(mx+2,my),(mx-6,my+6))
            paint('white',(mx-10,my-2),(mx-4,my-5),(mx+1,my),(mx-4,my+3))

Path(__file__).with_name('weapons.argb').write_bytes(ATLAS)

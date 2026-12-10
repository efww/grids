def lin(v):
    s = v / 255
    return s / 12.92 if s <= 0.04045 else ((s + 0.055) / 1.055) ** 2.4


def lum(c):
    return 0.2126 * lin(c >> 16 & 255) + 0.7152 * lin(c >> 8 & 255) + 0.0722 * lin(c & 255)


def con(a, b):
    x, y = lum(a), lum(b)
    return (max(x, y) + 0.05) / (min(x, y) + 0.05)


def blend(a, b, t):
    r = 0
    for sh in (16, 8, 0):
        x, y = a >> sh & 255, b >> sh & 255
        r |= int(round(x + (y - x) * t)) << sh
    return r


def tint(acc, card, text, dark):
    t = 0.55 if dark else 0.4
    while t > 0 and con(text, blend(card, acc, t)) < 4.5:
        t -= 0.05
    return blend(card, acc, max(t, 0))


L = (0xFFFFFF, 0x2A2825, [0x8DB5E8, 0xC5C5C5, 0xA99BE0, 0x8CC5A8, 0xEFAE92, 0xE7A1B5], False)
D = (0x26282C, 0xE6E8EB, [0x4C6FA8, 0x4B4B4B, 0x6A5AA8, 0x3E8676, 0xA8624A, 0xA65A78], True)
ok = True
for name, (card, text, acc, dark) in (("light", L), ("dark", D)):
    for c in acc + [0x003E92, 0x000000, 0xFFFFFF]:
        t = tint(c, card, text, dark)
        a, b = con(text, t), con(t, card)
        bad = a < 4.5 or (b < 1.15 and not (c == 0xFFFFFF and not dark))
        ok &= not bad
        print(name, "%06X" % c, "%06X" % t, round(a, 2), round(b, 2), "BAD" if bad else "")
    s = tint(acc[0], card, text, dark)
    print("sky blue?", (s & 255) > (s >> 16 & 255))
print("ALL OK" if ok else "FAIL")

/* `f128` (IEEE 754 binary128) lunak, bebas-libc: semua nilai lewat BIT `unsigned __int128`, pembulatan ke
 * terdekat-genap saja (JRG tidak punya mode pembulatan atau bendera). Satu fungsi pembulatan (`bungkus`) untuk
 * semua lebar; rancangannya di dokumentasi/src/llvm/rencana-pecahan-simd.md bagian "P4 + R3". */

typedef unsigned __int128 u128;
typedef __int128 i128;
typedef unsigned long long u64;

typedef struct { u128 hi, lo; } u256;

#define SATU ((u128)1)
#define TANDA (SATU << 127)
#define SENYAP (SATU << 111)
#define NAN_KANON (((u128)0x7fff << 112) | SENYAP)
#define BIAS 16383

static int msb128(u128 x) {
    u64 h = (u64)(x >> 64);
    return h ? 127 - __builtin_clzll(h) : 63 - __builtin_clzll((u64)x);
}

static int msb256(u256 x) { return x.hi ? 128 + msb128(x.hi) : (x.lo ? msb128(x.lo) : -1); }

static int banding256(u256 a, u256 b) {
    if (a.hi != b.hi) return a.hi < b.hi ? -1 : 1;
    return a.lo == b.lo ? 0 : (a.lo < b.lo ? -1 : 1);
}

static u256 tambah256(u256 a, u256 b) {
    u256 r = { a.hi + b.hi, a.lo + b.lo };
    r.hi += r.lo < a.lo;
    return r;
}

static u256 kurang256(u256 a, u256 b) {
    u256 r = { a.hi - b.hi - (a.lo < b.lo), a.lo - b.lo };
    return r;
}

/* Geser kanan `n` bit; bit tak nol yang terbuang dicatat di `*lekat`. */
static u256 kanan(u256 x, int n, int *lekat) {
    if (n <= 0) return x;
    if (n >= 256) { if (x.hi | x.lo) *lekat = 1; return (u256){ 0, 0 }; }
    if (n >= 128) {
        int m = n - 128;
        if (x.lo || (m && (x.hi << (128 - m)))) *lekat = 1;
        return (u256){ 0, m ? x.hi >> m : x.hi };
    }
    if (x.lo << (128 - n)) *lekat = 1;
    return (u256){ x.hi >> n, (x.lo >> n) | (x.hi << (128 - n)) };
}

/* Geser kiri `n` bit (0 <= n < 256); pemanggil menjamin tidak ada bit yang keluar. */
static u256 kiri(u256 x, int n) {
    if (n <= 0) return x;
    if (n >= 128) return (u256){ x.lo << (n - 128), 0 };
    return (u256){ (x.hi << n) | (x.lo >> (128 - n)), x.lo << n };
}

static u256 kali128(u128 a, u128 b) {
    u128 a0 = (u64)a, a1 = a >> 64, b0 = (u64)b, b1 = b >> 64;
    u128 p00 = a0 * b0, p01 = a0 * b1, p10 = a1 * b0, p11 = a1 * b1;
    u128 tengah = p01 + p10;
    u128 bawaan = tengah < p01;
    u128 lo = p00 + (tengah << 64);
    u128 hi = p11 + (tengah >> 64) + (bawaan << 64) + (lo < p00);
    return (u256){ hi, lo };
}

/* (-1)^s * sig * 2^e, plus `lekat` = ada bit tak nol DI BAWAH bit 0 sig, dibulatkan ke format bermantisa `m` bit
 * dan bereksponen `w` bit. Kalau `lekat`, pemanggil menjamin posisi pembulatan di atas bit 0 sig. */
static u128 bungkus(int s, int e, u256 sig, int lekat, int m, int w) {
    u128 tanda = (u128)s << (m + w);
    if (!(sig.hi | sig.lo)) return tanda;
    int bias = (1 << (w - 1)) - 1, emax = (1 << w) - 1;
    int p = msb256(sig);
    int be = e + p + bias;
    int geser = p - m;
    if (be <= 0) geser += 1 - be;
    u128 q;
    if (geser <= 0) {
        q = kiri(sig, -geser).lo;
    } else {
        int l = lekat;
        u256 t = kanan(sig, geser - 1, &l);
        int jaga = (int)(t.lo & 1);
        q = t.lo >> 1;
        if (jaga && (l || (q & 1))) q += 1;
        if (q >> (m + 1)) { q >>= 1; be += 1; }
    }
    if (q >> m) {
        int b = be <= 0 ? 1 : be;
        if (b >= emax) return tanda | ((u128)emax << m);
        return tanda | ((u128)b << m) | (q & ((SATU << m) - 1));
    }
    return tanda | q;
}

/* Jalur cepat `bungkus` untuk hasil `f128` NORMAL: sig digeser ke bingkai 128 bit berpuncak di bit 125 (13 bit
 * pembulatan, bit terbuang dan `lekat` dijam ke bit 0). Subnormal dan luapan lewat `bungkus`. */
static inline u128 bulat(int s, int e, u256 sig, int lekat) {
    int p = msb256(sig);
    if (p < 0) return (u128)s << 127;
    int be = e + p + BIAS, g = p - 125;
    if (be <= 0 || be >= 0x7fff) return bungkus(s, e, sig, lekat, 112, 15);
    u128 t;
    if (g <= 0) t = sig.lo << -g;
    else if (g < 128) { t = (sig.lo >> g) | (sig.hi << (128 - g)); lekat |= (sig.lo << (128 - g)) != 0; }
    else if (g == 128) { t = sig.hi; lekat |= sig.lo != 0; }
    else { t = sig.hi >> (g - 128); lekat |= sig.lo != 0 || (sig.hi << (256 - g)) != 0; }
    u128 sisa = (t & 0x1fff) | (u128)(lekat != 0);
    t >>= 13;
    if (sisa > 0x1000 || (sisa == 0x1000 && (t & 1))) {
        t += 1;
        if (t >> 113) { t >>= 1; if (++be >= 0x7fff) return ((u128)s << 127) | ((u128)0x7fff << 112); }
    }
    return ((u128)s << 127) | ((u128)be << 112) | (t & ((SATU << 112) - 1));
}

typedef struct { int s, jenis, e; u128 sig; } Urai;   /* jenis: 0 nol, 1 hingga, 2 tak hingga, 3 NaN */

static Urai buka(u128 x) {
    Urai u = { (int)(x >> 127), 1, 0, x & ((SATU << 112) - 1) };
    int be = (int)((x >> 112) & 0x7fff);
    if (be == 0x7fff) { u.jenis = u.sig ? 3 : 2; return u; }
    if (be == 0) {
        if (!u.sig) { u.jenis = 0; return u; }
        u.e = 1 - BIAS - 112;
        return u;
    }
    u.sig |= SATU << 112;
    u.e = be - BIAS - 112;
    return u;
}

/* sig di bit teratas 254 bingkai 256 bit; eksponen disesuaikan. */
static u256 letak(u256 sig, int *e) {
    int g = 254 - msb256(sig);
    *e -= g;
    return kiri(sig, g);
}

/* Jumlah dua nilai hingga tak nol yang sudah diletakkan `letak`. */
static u128 jumlah(int sa, int ea, u256 a, int sb, int eb, u256 b) {
    int l = 0, e;
    if (ea >= eb) { b = kanan(b, ea - eb, &l); e = ea; }
    else { a = kanan(a, eb - ea, &l); e = eb; }
    if (l) { if (ea >= eb) b.lo |= 1; else a.lo |= 1; }
    if (sa == sb) return bulat(sa, e, tambah256(a, b), 0);
    int c = banding256(a, b);
    if (c == 0) return 0;
    return c > 0 ? bulat(sa, e, kurang256(a, b), 0) : bulat(sb, e, kurang256(b, a), 0);
}

u128 jrg_f128_add(u128 a, u128 b) {
    Urai x = buka(a), y = buka(b);
    if (x.jenis == 3) return a | SENYAP;
    if (y.jenis == 3) return b | SENYAP;
    if (x.jenis == 2) return (y.jenis == 2 && x.s != y.s) ? NAN_KANON : a;
    if (y.jenis == 2) return b;
    if (x.jenis == 0) return y.jenis == 0 ? ((u128)(x.s & y.s) << 127) : b;
    if (y.jenis == 0) return a;
    /* Bingkai 128 bit: signifikan di bit 124, 12 bit jaga; bit yang terbuang dijam ke bit 0. */
    int ga = (x.sig >> 112) ? 12 : 124 - msb128(x.sig), gb = (y.sig >> 112) ? 12 : 124 - msb128(y.sig);
    u128 p = x.sig << ga, q = y.sig << gb;
    int ep = x.e - ga, eq = y.e - gb, sp = x.s, sq = y.s;
    if (ep < eq) { u128 t = p; p = q; q = t; int u = ep; ep = eq; eq = u; u = sp; sp = sq; sq = u; }
    int d = ep - eq;
    if (d >= 128) q = q != 0;
    else if (d) q = (q >> d) | ((q << (128 - d)) != 0);
    if (sp == sq) return bulat(sp, ep, (u256){ 0, p + q }, 0);
    if (p == q) return 0;
    return p > q ? bulat(sp, ep, (u256){ 0, p - q }, 0) : bulat(sq, ep, (u256){ 0, q - p }, 0);
}

u128 jrg_f128_sub(u128 a, u128 b) { return jrg_f128_add(a, b ^ TANDA); }

u128 jrg_f128_mul(u128 a, u128 b) {
    Urai x = buka(a), y = buka(b);
    int s = x.s ^ y.s;
    if (x.jenis == 3) return a | SENYAP;
    if (y.jenis == 3) return b | SENYAP;
    if (x.jenis == 2 || y.jenis == 2) {
        if (x.jenis == 0 || y.jenis == 0) return NAN_KANON;
        return ((u128)s << 127) | ((u128)0x7fff << 112);
    }
    if (x.jenis == 0 || y.jenis == 0) return (u128)s << 127;
    return bulat(s, x.e + y.e, kali128(x.sig, y.sig), 0);
}

/* Signifikan hingga tak nol dinormalkan ke bit 112. */
static void normal(Urai *u) {
    if (u->sig >> 112) return;
    int g = 112 - msb128(u->sig);
    u->sig <<= g;
    u->e -= g;
}

/* q·2^64 + digit = floor(r·2^64 / d), r < d, d berbit puncak 127; mengembalikan sisa baru (< d). */
static u128 digit_bagi(u128 r, u128 d, u128 *q) {
    u64 d1 = (u64)(d >> 64), r1 = (u64)(r >> 64);
    u128 qh = r1 >= d1 ? ~(u64)0 : r / d1;
    u256 n = { r >> 64, r << 64 }, t = kali128(qh, d);
    while (banding256(t, n) > 0) { t = kurang256(t, (u256){ 0, d }); qh--; }
    *q = (*q << 64) | qh;
    return kurang256(n, t).lo;
}

u128 jrg_f128_div(u128 a, u128 b) {
    Urai x = buka(a), y = buka(b);
    int s = x.s ^ y.s;
    u128 tanda = (u128)s << 127, tak_hingga = tanda | ((u128)0x7fff << 112);
    if (x.jenis == 3) return a | SENYAP;
    if (y.jenis == 3) return b | SENYAP;
    if (x.jenis == 2) return y.jenis == 2 ? NAN_KANON : tak_hingga;
    if (y.jenis == 2) return tanda;
    if (y.jenis == 0) return x.jenis == 0 ? NAN_KANON : tak_hingga;
    if (x.jenis == 0) return tanda;
    normal(&x);
    normal(&y);
    /* Pembagian panjang berbasis 2^64 (Knuth D) atas N < d yang dinormalkan ke bit 127: dua digit hasil bagi. */
    u128 n = x.sig << 15, d = y.sig << 15, q = 0;
    int geser = 0;
    if (n >= d) { n >>= 1; geser = 1; }
    for (int i = 0; i < 2; i++) n = digit_bagi(n, d, &q);
    return bulat(s, x.e - y.e + geser - 128, (u256){ 0, q }, n != 0);
}

u128 jrg_f128_sqrt(u128 a) {
    Urai x = buka(a);
    if (x.jenis == 3) return a | SENYAP;
    if (x.jenis == 0) return a;
    if (x.s) return NAN_KANON;
    if (x.jenis == 2) return a;
    normal(&x);
    if (x.e & 1) { x.sig <<= 1; x.e -= 1; }
    /* Radikan sig·2^118 (< 2^232): 24 bit teratas nol, jadi 116 pasangan bit dibaca dari puncak bingkai. */
    u256 r = kiri((u256){ 0, x.sig }, 118 + 24);
    u128 akar = 0, sisa = 0;
    for (int i = 0; i < 116; i++) {
        u128 dua = r.hi >> 126;
        r = (u256){ (r.hi << 2) | (r.lo >> 126), r.lo << 2 };
        sisa = (sisa << 2) | dua;
        u128 coba = (akar << 2) | 1;
        if (sisa >= coba) { sisa -= coba; akar = (akar << 1) | 1; } else akar <<= 1;
    }
    return bulat(0, (x.e - 118) / 2, (u256){ 0, akar }, sisa != 0);
}

/* a * b + c dengan satu pembulatan. */
u128 jrg_f128_fma(u128 a, u128 b, u128 c) {
    Urai x = buka(a), y = buka(b), z = buka(c);
    int s = x.s ^ y.s;
    if (x.jenis == 3) return a | SENYAP;
    if (y.jenis == 3) return b | SENYAP;
    if (z.jenis == 3) return c | SENYAP;
    if (x.jenis == 2 || y.jenis == 2) {
        if (x.jenis == 0 || y.jenis == 0) return NAN_KANON;
        if (z.jenis == 2 && z.s != s) return NAN_KANON;
        return ((u128)s << 127) | ((u128)0x7fff << 112);
    }
    if (z.jenis == 2) return c;
    if (x.jenis == 0 || y.jenis == 0) return jrg_f128_add((u128)s << 127, c);
    int ep = x.e + y.e;
    u256 p = kali128(x.sig, y.sig);
    if (z.jenis == 0) return bulat(s, ep, p, 0);
    p = letak(p, &ep);
    u256 pc = letak((u256){ 0, z.sig }, &z.e);
    return jumlah(s, ep, p, z.s, z.e, pc);
}

/* -1, 0, 1, atau 2 kalau tak berurutan (ada NaN). */
int jrg_f128_banding(u128 a, u128 b) {
    Urai x = buka(a), y = buka(b);
    if (x.jenis == 3 || y.jenis == 3) return 2;
    if (x.jenis == 0 && y.jenis == 0) return 0;
    if (x.s != y.s) return x.s ? -1 : 1;
    u128 ma = a & ~TANDA, mb = b & ~TANDA;
    int c = ma == mb ? 0 : (ma < mb ? -1 : 1);
    return x.s ? -c : c;
}

/* Pecahan berformat (m, w) dari bitnya ke f128, tepat. */
static u128 lebarkan(u64 bit, int m, int w) {
    int s = (int)(bit >> (m + w)), emax = (1 << w) - 1, bias = (1 << (w - 1)) - 1;
    int be = (int)((bit >> m) & (u64)emax);
    u128 f = bit & ((1ULL << m) - 1);
    u128 tanda = (u128)s << 127;
    if (be == emax) return tanda | ((u128)0x7fff << 112) | (f << (112 - m));
    if (be == 0 && !f) return tanda;
    int e = be == 0 ? 1 - bias - m : be - bias - m;
    if (be) f |= SATU << m;
    return bulat(s, e, (u256){ 0, f }, 0);
}

/* f128 ke format (m, w): dibulatkan, NaN tetap NaN (senyap). */
static u64 sempitkan(u128 a, int m, int w) {
    Urai x = buka(a);
    u64 tanda = (u64)x.s << (m + w), puncak = (u64)((1 << w) - 1) << m;
    if (x.jenis == 3) return tanda | puncak | (1ULL << (m - 1)) | (u64)(x.sig >> (112 - m));
    if (x.jenis == 2) return tanda | puncak;
    if (x.jenis == 0) return tanda;
    return (u64)bungkus(x.s, x.e, (u256){ 0, x.sig }, 0, m, w);
}

typedef union { double d; u64 u; } BitF64;
typedef union { float f; unsigned u; } BitF32;

u128 jrg_f128_dari_f64(double d) { BitF64 b = { .d = d }; return lebarkan(b.u, 52, 11); }
u128 jrg_f128_dari_f32(float f) { BitF32 b = { .f = f }; return lebarkan(b.u, 23, 8); }
double jrg_f128_ke_f64(u128 a) { BitF64 b = { .u = sempitkan(a, 52, 11) }; return b.d; }
float jrg_f128_ke_f32(u128 a) { BitF32 b = { .u = (unsigned)sempitkan(a, 23, 8) }; return b.f; }

u128 jrg_f128_dari_u128(u128 v) { return bulat(0, 0, (u256){ 0, v }, 0); }

u128 jrg_f128_dari_i128(i128 v) {
    int s = v < 0;
    return bulat(s, 0, (u256){ 0, s ? (u128)0 - (u128)v : (u128)v }, 0);
}

/* Dipotong ke arah nol. `*status`: 0 sah, 1 NaN, 2 tak hingga, 3 di luar 128 bit — urutan `konversi::float_ke_bulat`. */
i128 jrg_f128_ke_i128(u128 a, int *status) {
    Urai x = buka(a);
    *status = 0;
    if (x.jenis == 3) { *status = 1; return 0; }
    if (x.jenis == 2) { *status = 2; return 0; }
    if (x.jenis == 0) return 0;
    u128 v;
    if (x.e >= 0) {
        if (msb128(x.sig) + x.e >= 127) {
            if (x.s && msb128(x.sig) + x.e == 127 && x.sig == (SATU << msb128(x.sig))) return (i128)TANDA;
            *status = 3;
            return 0;
        }
        v = x.sig << x.e;
    } else {
        v = x.e <= -128 ? 0 : x.sig >> -x.e;
    }
    return x.s ? -(i128)v : (i128)v;
}

/* 0 potong, 1 lantai, 2 atap, 3 bulat setengah-menjauhi-nol (aturan `f64::round` acuan). */
static u128 bulatkan(u128 a, int cara) {
    int be = (int)((a >> 112) & 0x7fff), s = (int)(a >> 127);
    u128 mag = a & ~TANDA;
    if (be >= BIAS + 112) return a;
    u128 satu = (u128)BIAS << 112;
    if (be < BIAS) {
        if (!mag) return a;
        u128 tanda = (u128)s << 127;
        if (cara == 1 && s) return tanda | satu;
        if (cara == 2 && !s) return satu;
        if (cara == 3 && be == BIAS - 1) return tanda | satu;
        return tanda;
    }
    int k = BIAS + 112 - be;
    u128 topeng = (SATU << k) - 1, sisa = a & topeng, potong = a & ~topeng;
    if (!sisa) return a;
    int naik = (cara == 1 && s) || (cara == 2 && !s) || (cara == 3 && (a & (SATU << (k - 1))));
    return naik ? potong + (SATU << k) : potong;
}

u128 jrg_f128_trunc(u128 a) { return bulatkan(a, 0); }
u128 jrg_f128_floor(u128 a) { return bulatkan(a, 1); }
u128 jrg_f128_ceil(u128 a) { return bulatkan(a, 2); }
u128 jrg_f128_round(u128 a) { return bulatkan(a, 3); }

/* Pintu ABI penunjuk untuk IR LLVM dan Rust: `__int128` lewat nilai berbeda per sasaran (pasangan `i64` di x86_64
 * SysV, penunjuk di MSVC, `i128` di aarch64/wasm), penunjuk sama di semua sasaran. Badannya fungsi di atas. */
/* Ditulis tanpa makro: `build.rs` memindai nama `jrg_` dari teksnya untuk diganti `jrgc_` di `jrgc`. */
void jrg_f128_add_p(u128 *r, const u128 *a, const u128 *b) { *r = jrg_f128_add(*a, *b); }
void jrg_f128_sub_p(u128 *r, const u128 *a, const u128 *b) { *r = jrg_f128_sub(*a, *b); }
void jrg_f128_mul_p(u128 *r, const u128 *a, const u128 *b) { *r = jrg_f128_mul(*a, *b); }
void jrg_f128_div_p(u128 *r, const u128 *a, const u128 *b) { *r = jrg_f128_div(*a, *b); }
void jrg_f128_sqrt_p(u128 *r, const u128 *a) { *r = jrg_f128_sqrt(*a); }
void jrg_f128_trunc_p(u128 *r, const u128 *a) { *r = jrg_f128_trunc(*a); }
void jrg_f128_floor_p(u128 *r, const u128 *a) { *r = jrg_f128_floor(*a); }
void jrg_f128_ceil_p(u128 *r, const u128 *a) { *r = jrg_f128_ceil(*a); }
void jrg_f128_round_p(u128 *r, const u128 *a) { *r = jrg_f128_round(*a); }
void jrg_f128_fma_p(u128 *r, const u128 *a, const u128 *b, const u128 *c) { *r = jrg_f128_fma(*a, *b, *c); }
int jrg_f128_banding_p(const u128 *a, const u128 *b) { return jrg_f128_banding(*a, *b); }
void jrg_f128_dari_f64_p(u128 *r, double d) { *r = jrg_f128_dari_f64(d); }
void jrg_f128_dari_f32_p(u128 *r, float f) { *r = jrg_f128_dari_f32(f); }
void jrg_f128_dari_i128_p(u128 *r, const i128 *v) { *r = jrg_f128_dari_i128(*v); }
void jrg_f128_dari_u128_p(u128 *r, const u128 *v) { *r = jrg_f128_dari_u128(*v); }
double jrg_f128_ke_f64_p(const u128 *a) { return jrg_f128_ke_f64(*a); }
float jrg_f128_ke_f32_p(const u128 *a) { return jrg_f128_ke_f32(*a); }
/* Status seperti `jrg_f128_ke_i128`; hasil ke `*r`. */
int jrg_f128_ke_i128_p(i128 *r, const u128 *a) { int s; *r = jrg_f128_ke_i128(*a, &s); return s; }

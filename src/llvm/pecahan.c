/* Tampil pecahan JRG dalam C bebas-libc, aturan `Display` acuan: tak bulat = digit terpendek bolak-balik (Ryu)
 * ditata POSISIONAL; bulat = nilai TEPAT + ".0"; `{:.N}` = nilai tepat dibulatkan setengah-genap. NaN, inf, -inf.
 * C tidak mengalokasi: semua menulis ke penyangga pemanggil. Rancangan: rencana-pecahan-simd.md "P4 + R3". */
/* Disambung SESUDAH `ryu.c` (sumber C runtime satu unit, lihat `SUMBER_C_RUNTIME`). */

typedef unsigned long long u64;
typedef unsigned int u32;
typedef unsigned __int128 u128;

/* Panjang terbesar `jrg_tampil_f64` (subnormal terkecil: "-0." + 323 nol + 17 digit) dan `jrg_tampil_f32`. */
#define JRG_TAMPIL_F64_MAKS 352
#define JRG_TAMPIL_F32_MAKS 64
/* `{:.N}`: digit sesudah 1 100 desimal selalu nol (nilai `f64` tepat punya paling banyak 1 074) — pemanggil yang
 * menempelkan nol sisanya. Penyangga: tanda + 309 digit bulat + "." + 1 100. */
#define JRG_DESIMAL_N_MAKS 1100
#define JRG_DESIMAL_F64_MAKS 1416

/* Bignum: limb 32 bit, urut kecil dulu, penyangga milik pemanggil (`BN(x, kap)`): `f64` cukup 160 limb
 * (m·2^1024, m·10^1100), `f128` sampai ±1 800 (urai titik tengah subnormal: ±11 600 digit lawan 10^16 600). */
typedef struct { int n; u32 *d; } Bn;
#define BN(x, kap) u32 x##_ruang[kap]; Bn x = { 0, x##_ruang }
#define BN_F64 160

static void bn_salin(Bn *a, const Bn *b) { a->n = b->n; for (int i = 0; i < b->n; i++) a->d[i] = b->d[i]; }

static void bn_u64(Bn *b, u64 v) {
    b->n = 0;
    while (v) { b->d[b->n++] = (u32)v; v >>= 32; }
}

static void bn_kali_kecil(Bn *b, u32 k) {
    u64 bawa = 0;
    for (int i = 0; i < b->n; i++) { u64 t = (u64)b->d[i] * k + bawa; b->d[i] = (u32)t; bawa = t >> 32; }
    if (bawa) b->d[b->n++] = (u32)bawa;
}

static void bn_kiri(Bn *b, int bit) {
    if (!b->n || !bit) return;
    int limb = bit / 32, sisa = bit % 32;
    if (sisa) {
        u32 bawa = 0;
        for (int i = 0; i < b->n; i++) { u32 t = b->d[i]; b->d[i] = (t << sisa) | bawa; bawa = t >> (32 - sisa); }
        if (bawa) b->d[b->n++] = bawa;
    }
    if (limb) {
        for (int i = b->n - 1; i >= 0; i--) b->d[i + limb] = b->d[i];
        for (int i = 0; i < limb; i++) b->d[i] = 0;
        b->n += limb;
    }
}

/* b /= k, mengembalikan sisa. */
static u32 bn_bagi_kecil(Bn *b, u32 k) {
    u64 sisa = 0;
    for (int i = b->n - 1; i >= 0; i--) { u64 t = (sisa << 32) | b->d[i]; b->d[i] = (u32)(t / k); sisa = t % k; }
    while (b->n && !b->d[b->n - 1]) b->n--;
    return (u32)sisa;
}

/* Digit desimal b (dihabiskan) ke `keluar`, kanan-rata; mengembalikan jumlah digit. b nol → "0". */
static int bn_digit(Bn *b, char *keluar) {
    int n = 0;
    while (b->n) {
        u32 r = bn_bagi_kecil(b, 1000000000u);
        for (int i = 0; i < 9; i++) { keluar[n++] = (char)('0' + r % 10); r /= 10; }
    }
    while (n > 1 && keluar[n - 1] == '0') n--;
    if (!n) keluar[n++] = '0';
    for (int i = 0; i < n / 2; i++) { char t = keluar[i]; keluar[i] = keluar[n - 1 - i]; keluar[n - 1 - i] = t; }
    return n;
}

static int tulis_u64(u64 v, char *p) {
    char t[20];
    int n = 0;
    do { t[n++] = (char)('0' + v % 10); v /= 10; } while (v);
    for (int i = 0; i < n; i++) p[i] = t[n - 1 - i];
    return n;
}

static int salin(char *p, const char *s) { int n = 0; while (s[n]) { p[n] = s[n]; n++; } return n; }

/* Bilangan bulat tepat m·2^e (e boleh negatif, nilainya pasti bulat) ke digit. */
static int bulat_tepat(u64 m, int e, char *p) {
    if (e <= 0) return tulis_u64(m >> -e, p);
    if (e < 64 - (64 - __builtin_clzll(m | 1)) ) return tulis_u64(m << e, p);
    BN(b, BN_F64);
    bn_u64(&b, m);
    bn_kiri(&b, e);
    return bn_digit(&b, p);
}

/* digit (d, panjang L) × 10^e10 ditata posisional seperti `Display` Rust. */
static int posisional_teks(const char *d, int L, int e10, char *p) {
    int pos = L + e10, n = 0;
    if (pos <= 0) {
        p[n++] = '0'; p[n++] = '.';
        for (int i = 0; i < -pos; i++) p[n++] = '0';
        for (int i = 0; i < L; i++) p[n++] = d[i];
    } else if (pos < L) {
        for (int i = 0; i < pos; i++) p[n++] = d[i];
        p[n++] = '.';
        for (int i = pos; i < L; i++) p[n++] = d[i];
    } else {
        for (int i = 0; i < L; i++) p[n++] = d[i];
        for (int i = L; i < pos; i++) p[n++] = '0';
    }
    return n;
}

static int posisional(u64 mant, int e10, char *p) {
    char d[20];
    return posisional_teks(d, tulis_u64(mant, d), e10, p);
}

typedef union { double d; u64 u; } BitD;
typedef union { float f; u32 u; } BitF;

/* Tak hingga/NaN: "NaN", "inf", "-inf"; 0 kalau hingga. */
static int khusus(int tanda, int nan, char *p) {
    if (nan) return salin(p, "NaN");
    return tanda ? salin(p, "-inf") : salin(p, "inf");
}

u64 jrg_tampil_f64(double v, char *p) {
    BitD b = { .d = v };
    int tanda = (int)(b.u >> 63), be = (int)((b.u >> 52) & 0x7ff);
    u64 f = b.u & ((1ULL << 52) - 1);
    if (be == 0x7ff) return (u64)khusus(tanda, f != 0, p);
    int n = 0;
    if (tanda) p[n++] = '-';
    u64 m = be ? f | (1ULL << 52) : f;
    int e = be ? be - 1075 : -1074;
    /* bulat: e >= 0, atau bit di bawah titik semuanya nol */
    int bulat = !m || e >= 0 || (e > -64 && !(m & ((1ULL << -e) - 1)));
    if (bulat) {
        n += m ? bulat_tepat(m, e, p + n) : (p[n] = '0', 1);
        p[n++] = '.'; p[n++] = '0';
        return (u64)n;
    }
    floating_decimal_64 r = d2d(f, (uint32_t)be);
    return (u64)(n + posisional(r.mantissa, r.exponent, p + n));
}

u64 jrg_tampil_f32(float v, char *p) {
    BitF b = { .f = v };
    int tanda = (int)(b.u >> 31), be = (int)((b.u >> 23) & 0xff);
    u32 f = b.u & ((1u << 23) - 1);
    if (be == 0xff) return (u64)khusus(tanda, f != 0, p);
    int n = 0;
    if (tanda) p[n++] = '-';
    u64 m = be ? f | (1u << 23) : f;
    int e = be ? be - 150 : -149;
    int bulat = !m || e >= 0 || (e > -64 && !(m & ((1ULL << -e) - 1)));
    if (bulat) {
        if (!m) p[n++] = '0';
        else if (e <= 0) n += tulis_u64(m >> -e, p + n);
        else n += bulat_tepat(m, e, p + n);
        p[n++] = '.'; p[n++] = '0';
        return (u64)n;
    }
    floating_decimal_32 r = f2d(f, (uint32_t)be);
    return (u64)(n + posisional(r.mantissa, r.exponent, p + n));
}

/* `{:.N}` atas `f64` hingga, N <= JRG_DESIMAL_N_MAKS: nilai tepat m·2^e dikali 10^N, dibagi 2^-e, dibulatkan
 * setengah-genap; tanda nol negatif tetap ditulis (aturan Rust). */
u64 jrg_desimal_f64(double v, int nd, char *p) {
    BitD b = { .d = v };
    int tanda = (int)(b.u >> 63), be = (int)((b.u >> 52) & 0x7ff);
    u64 f = b.u & ((1ULL << 52) - 1);
    if (be == 0x7ff) return (u64)khusus(tanda, f != 0, p);
    int n = 0;
    if (tanda) p[n++] = '-';
    u64 m = be ? f | (1ULL << 52) : f;
    int e = be ? be - 1075 : -1074;
    char dg[JRG_DESIMAL_F64_MAKS];
    int L;
    if (!m) { L = 1; dg[0] = '0'; }
    else if (e >= 0) {
        L = bulat_tepat(m, e, dg);
        for (int i = 0; i < nd; i++) dg[L++] = '0';
    } else {
        BN(q, BN_F64);
        bn_u64(&q, m);
        for (int i = 0; i < nd; i++) bn_kali_kecil(&q, 10);
        int k = -e;
        /* sisa = q mod 2^k, dibandingkan dengan 2^(k-1); lalu q >>= k */
        int naik = 0;
        {
            int limb = k / 32, bit = k % 32;
            u32 setengah_bit = (u32)1 << ((k - 1) % 32);
            int limb_setengah = (k - 1) / 32;
            int lebih = 0, pas = 0;
            u32 di = limb_setengah < q.n ? q.d[limb_setengah] : 0;
            int atas = (di & setengah_bit) != 0;
            int bawah = (di & (setengah_bit - 1)) != 0;
            for (int i = 0; i < limb_setengah && i < q.n && !bawah; i++) bawah = q.d[i] != 0;
            lebih = atas && bawah;
            pas = atas && !bawah;
            /* geser kanan k */
            int rn = 0;
            for (int i = limb; i < q.n; i++) {
                u32 lo = q.d[i] >> bit, hi = (bit && i + 1 < q.n) ? q.d[i + 1] << (32 - bit) : 0;
                q.d[rn++] = lo | hi;
            }
            q.n = rn;
            while (q.n && !q.d[q.n - 1]) q.n--;
            naik = lebih || (pas && q.n && (q.d[0] & 1));
        }
        if (naik) {
            int i = 0;
            while (i < q.n && ++q.d[i] == 0) i++;
            if (i == q.n) q.d[q.n++] = 1;
        }
        L = bn_digit(&q, dg);
        /* q = nilai·10^nd: pastikan paling sedikit nd+1 digit (nol di depan) */
        if (L < nd + 1) {
            int g = nd + 1 - L;
            for (int i = L - 1; i >= 0; i--) dg[i + g] = dg[i];
            for (int i = 0; i < g; i++) dg[i] = '0';
            L += g;
        }
    }
    if (!m) for (int i = 0; i < nd; i++) dg[L++] = '0';
    int bulat_len = L - nd;
    for (int i = 0; i < bulat_len; i++) p[n++] = dg[i];
    if (nd) {
        p[n++] = '.';
        for (int i = bulat_len; i < L; i++) p[n++] = dg[i];
    }
    return (u64)n;
}

/* ---- Urai: tata bahasa `str::parse::<f64>` Rust (tanda, digit[.digit][e±digit], `inf`/`infinity`/`nan` tanpa
 * peduli huruf besar). Jalur cepat Clinger (<= 15 digit, |e| <= 22, nilai tepat dalam `double`), selebihnya bignum:
 * D·10^E dibagi bit demi bit, dibulatkan genap sekali ke lebar sasaran (tanpa pembulatan ganda lewat `f64`). */
#define URAI_DIGIT_F64 800
#define URAI_DIGIT_F128 11600

static int bn_banding(const Bn *a, const Bn *b) {
    if (a->n != b->n) return a->n > b->n ? 1 : -1;
    for (int i = a->n - 1; i >= 0; i--) if (a->d[i] != b->d[i]) return a->d[i] > b->d[i] ? 1 : -1;
    return 0;
}

static void bn_kurang(Bn *a, const Bn *b) {
    long long pinjam = 0;
    for (int i = 0; i < a->n; i++) {
        long long t = (long long)a->d[i] - (i < b->n ? b->d[i] : 0) - pinjam;
        pinjam = t < 0;
        a->d[i] = (u32)(t + (pinjam ? (1LL << 32) : 0));
    }
    while (a->n && !a->d[a->n - 1]) a->n--;
}

static int bn_bit(const Bn *b) { return b->n ? 32 * (b->n - 1) + 32 - __builtin_clz(b->d[b->n - 1]) : 0; }

static void bn_pangkat10(Bn *b, int k) {
    while (k >= 9) { bn_kali_kecil(b, 1000000000u); k -= 9; }
    static const u32 p[9] = { 1, 10, 100, 1000, 10000, 100000, 1000000, 10000000, 100000000 };
    if (k) bn_kali_kecil(b, p[k]);
}

/* floor(b / 2^dari) dipotong ke 32·limb bit (dari boleh negatif: b < 2^(dari + 32·limb), digeser kiri). */
static u128 bn_atas(const Bn *b, int dari, int limb) {
    if (dari < 0) return bn_atas(b, 0, limb) << -dari;
    int l0 = dari / 32, sisa = dari % 32;
    u128 r = 0;
    for (int j = 0; j < limb; j++) {
        int i = l0 + j;
        u32 lo = i < b->n ? b->d[i] : 0, hi = i + 1 < b->n ? b->d[i + 1] : 0;
        u32 kata = sisa ? (lo >> sisa) | (hi << (32 - sisa)) : lo;
        r |= (u128)kata << (32 * j);
    }
    return r;
}

static void bn_kali64(Bn *h, const Bn *a, u64 k) {  /* h tidak boleh sama dengan a */
    h->n = a->n + 2;
    for (int i = 0; i < h->n; i++) h->d[i] = 0;
    u32 kk[2] = { (u32)k, (u32)(k >> 32) };
    for (int j = 0; j < 2; j++) {
        u64 bawa = 0;
        for (int i = 0; i < a->n; i++) {
            u64 t = (u64)a->d[i] * kk[j] + h->d[i + j] + bawa;
            h->d[i + j] = (u32)t;
            bawa = t >> 32;
        }
        for (int i = a->n + j; bawa; i++) { u64 t = (u64)h->d[i] + bawa; h->d[i] = (u32)t; bawa = t >> 32; }
    }
    while (h->n && !h->d[h->n - 1]) h->n--;
}

static int puncak128(u128 x) { u64 h = (u64)(x >> 64); return h ? 127 - __builtin_clzll(h) : 63 - __builtin_clzll((u64)x); }

/* Bulatkan sig·2^e (`lekat` = ada bit tak nol di bawahnya) ke biner m bit pecahan, w bit eksponen; terdekat-genap. */
static u128 bulat_biner(int tanda, u128 sig, int e, int lekat, int m, int w) {
    u128 t = (u128)tanda << (m + w), satu = 1;
    if (!sig) return t;
    int bias = (1 << (w - 1)) - 1, emax = (1 << w) - 1;
    int p = puncak128(sig), be = e + p + bias, geser = p - m;
    if (be <= 0) geser += 1 - be;
    u128 q;
    int sisa_atas, sisa_bawah;
    if (geser <= 0) { q = sig << -geser; sisa_atas = 0; sisa_bawah = lekat; }
    else if (geser > 128) { q = 0; sisa_atas = 0; sisa_bawah = 1; }
    else {
        q = geser == 128 ? 0 : sig >> geser;
        u128 buang = geser == 128 ? sig : sig & ((satu << geser) - 1), separuh = satu << (geser - 1);
        sisa_atas = (buang & separuh) != 0;
        sisa_bawah = lekat || (buang & (separuh - 1));
    }
    if (sisa_atas && (sisa_bawah || (q & 1))) q++;
    /* q bisa naik ke 2^(m+1) (normal berikutnya) atau ke 2^m (subnormal jadi normal): pola bit tetap benar. */
    int eb = be <= 0 ? 0 : be;
    if (be > 0 && (q >> (m + 1))) { q >>= 1; eb++; }
    if (eb >= emax) return t | ((u128)emax << m);
    if (be > 0) return t | ((u128)eb << m) | (q & ((satu << m) - 1));
    return t | q;
}

static int sama_huruf(const char *s, u64 n, const char *kata) {
    u64 i = 0;
    for (; kata[i]; i++) if (i >= n || (s[i] | 0x20) != kata[i]) return 0;
    return i == n;
}

/* Satu digit hasil bagi basis 2^64 atas D < Q·2^64: D ← sisa. T ruang kerja. */
static u64 digit_bn(Bn *D, const Bn *Q, Bn *T) {
    int sb = bn_bit(Q);
    u128 dtop = bn_atas(D, sb - 64, 4);
    u64 qtop = (u64)bn_atas(Q, sb - 64, 2);
    u128 tq = dtop / qtop;
    u64 q = tq >> 64 ? ~0ULL : (u64)tq;
    bn_kali64(T, Q, q);
    while (bn_banding(T, D) > 0) { bn_kurang(T, Q); q--; }
    bn_kurang(D, T);
    while (bn_banding(D, Q) >= 0) { bn_kurang(D, Q); q++; }
    return q;
}

/* 0 = sah (pola bit di *bit), 1 = bukan bilangan. m/w: 23/8 `f32`, 52/11 `f64`, 112/15 `f128`.
 * `dg` paling sedikit `maks_digit`; D, Q, Qs, T berkapasitas cukup (lihat `BN`). */
static int urai(const char *s, u64 n, int m, int w, u128 *bit, char *dg, int maks_digit, Bn *D, Bn *Q, Bn *Qs, Bn *T) {
    u64 i = 0;
    int tanda = 0;
    if (i < n && (s[i] == '+' || s[i] == '-')) tanda = s[i++] == '-';
    const char *r = s + i;
    u64 rn = n - i;
    int lebar = 1 + m + w;
    u128 eksp_penuh = (((u128)1 << w) - 1) << m, t = (u128)tanda << (lebar - 1);
    if (sama_huruf(r, rn, "inf") || sama_huruf(r, rn, "infinity")) { *bit = t | eksp_penuh; return 0; }
    if (sama_huruf(r, rn, "nan")) { *bit = eksp_penuh | ((u128)1 << (m - 1)); return 0; }
    int nd = 0, ada_digit = 0, lebih = 0;
    long e10 = 0;
    for (; i < n && s[i] >= '0' && s[i] <= '9'; i++) {
        ada_digit = 1;
        if (nd == 0 && s[i] == '0') continue;
        if (nd < maks_digit) dg[nd++] = s[i]; else { lebih |= s[i] != '0'; e10++; }
    }
    if (i < n && s[i] == '.') {
        for (i++; i < n && s[i] >= '0' && s[i] <= '9'; i++) {
            ada_digit = 1;
            if (nd == 0 && s[i] == '0') { e10--; continue; }
            if (nd < maks_digit) { dg[nd++] = s[i]; e10--; } else lebih |= s[i] != '0';
        }
    }
    if (!ada_digit) return 1;
    if (i < n && (s[i] == 'e' || s[i] == 'E')) {
        i++;
        int neg = 0;
        if (i < n && (s[i] == '+' || s[i] == '-')) neg = s[i++] == '-';
        if (i >= n) return 1;
        long x = 0;
        for (; i < n && s[i] >= '0' && s[i] <= '9'; i++) if (x < 100000000) x = x * 10 + (s[i] - '0');
        e10 += neg ? -x : x;
    }
    if (i != n) return 1;
    if (!nd) { *bit = t; return 0; }
    /* batas besaran: di atas maksimum jadi tak hingga, di bawah setengah subnormal terkecil jadi nol */
    long mag = (long)nd + e10, atas = m == 112 ? 4934 : m == 52 ? 310 : 40, bawah = m == 112 ? -4967 : m == 52 ? -325 : -46;
    if (mag > atas) { *bit = t | eksp_penuh; return 0; }
    if (mag < bawah) { *bit = t; return 0; }
    /* Clinger: mantisa muat tepat dan 10^|e| tepat di double */
    if (!lebih && nd <= 15 && e10 >= -22 && e10 <= 22 && m == 52) {
        static const double p10[23] = { 1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13,
                                        1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22 };
        u64 v = 0;
        for (int k = 0; k < nd; k++) v = v * 10 + (u64)(dg[k] - '0');
        double d = (double)v;
        d = e10 >= 0 ? d * p10[e10] : d / p10[-e10];
        BitD b = { .d = d };
        *bit = t | b.u;
        return 0;
    }
    D->n = 0;
    for (int k = 0; k < nd; k += 9) {
        u32 kel = 0, kali = 1;
        for (int j = k; j < k + 9 && j < nd; j++) { kel = kel * 10 + (u32)(dg[j] - '0'); kali *= 10; }
        bn_kali_kecil(D, kali);
        u64 bawa = kel;
        for (int j = 0; j < D->n && bawa; j++) { u64 x = (u64)D->d[j] + bawa; D->d[j] = (u32)x; bawa = x >> 32; }
        if (bawa) D->d[D->n++] = (u32)bawa;
    }
    /* `lebih`: ekor tak nol terpotong — tempel digit 1 sesudahnya (aman: batas digit di atas yang bisa menentukan). */
    if (lebih) {
        bn_kali_kecil(D, 10);
        u64 bawa = 1;
        for (int j = 0; j < D->n && bawa; j++) { u64 x = (u64)D->d[j] + bawa; D->d[j] = (u32)x; bawa = x >> 32; }
        if (bawa) D->d[D->n++] = 1;
        e10--;
    }
    bn_u64(Q, 1);
    if (e10 >= 0) bn_pangkat10(D, (int)e10);
    else bn_pangkat10(Q, (int)-e10);
    /* Skala D/Q ke [2^63, 2^64): nilai = (D/Q)·2^e2; hasil bagi 64 bit (f128: lalu 64 bit lagi), sisa jadi `lekat`. */
    int k = bn_bit(Q) - bn_bit(D) + 63;
    if (k > 0) bn_kiri(D, k); else if (k < 0) bn_kiri(Q, -k);
    int e2 = -k;
    bn_salin(Qs, Q);
    bn_kiri(Qs, 63);
    if (bn_banding(D, Qs) < 0) { bn_kiri(D, 1); e2--; }
    u128 sig = digit_bn(D, Q, T);
    if (m > 60) {
        bn_kiri(D, 64);
        sig = (sig << 64) | digit_bn(D, Q, T);
        e2 -= 64;
    }
    *bit = bulat_biner(tanda, sig, e2, D->n != 0, m, w);
    return 0;
}

int jrg_urai_f64(const char *s, u64 n, double *hasil) {
    char dg[URAI_DIGIT_F64];
    BN(D, BN_F64); BN(Q, BN_F64); BN(Qs, BN_F64); BN(T, BN_F64);
    u128 b;
    if (urai(s, n, 52, 11, &b, dg, URAI_DIGIT_F64, &D, &Q, &Qs, &T)) return 1;
    BitD x = { .u = (u64)b };
    *hasil = x.d;
    return 0;
}

int jrg_urai_f32(const char *s, u64 n, float *hasil) {
    char dg[URAI_DIGIT_F64];
    BN(D, BN_F64); BN(Q, BN_F64); BN(Qs, BN_F64); BN(T, BN_F64);
    u128 b;
    if (urai(s, n, 23, 8, &b, dg, URAI_DIGIT_F64, &D, &Q, &Qs, &T)) return 1;
    BitF x = { .u = (u32)b };
    *hasil = x.f;
    return 0;
}

#define BN_F128 1800
/* Pola bit `f128` (binary128) dari teks; 0 = sah. */
int jrg_urai_f128(const char *s, u64 n, u128 *hasil) {
    char dg[URAI_DIGIT_F128];
    BN(D, BN_F128); BN(Q, BN_F128); BN(Qs, BN_F128); BN(T, BN_F128);
    return urai(s, n, 112, 15, hasil, dg, URAI_DIGIT_F128, &D, &Q, &Qs, &T);
}

/* ---- Tampil `f128`: bulat = nilai TEPAT + ".0" (aturan `f64`); selain itu digit terpendek yang bolak-balik dan
 * terdekat ke nilainya (Burger-Dybvig atas bignum; batas inklusif kalau mantisa genap, seri tepat ke atas — aturan
 * Ryu/Rust yang sama). Generik per lebar: `tampil_umum` atas `f64` dibandingkan dengan Ryu oleh uji_tampil128. */
#define BN_TAMPIL 600
#define JRG_TAMPIL_F128_MAKS 5040

static void bn_tambah(Bn *h, const Bn *a, const Bn *b) {
    int n = a->n > b->n ? a->n : b->n;
    u64 bawa = 0;
    for (int i = 0; i < n; i++) {
        u64 t = (u64)(i < a->n ? a->d[i] : 0) + (i < b->n ? b->d[i] : 0) + bawa;
        h->d[i] = (u32)t; bawa = t >> 32;
    }
    h->n = n;
    if (bawa) h->d[h->n++] = (u32)bawa;
}

static void bn_u128(Bn *b, u128 v) { b->n = 0; while (v) { b->d[b->n++] = (u32)v; v >>= 32; } }

/* Digit terpendek f·2^e (f < 2^(m+1)) ke dg; *e10 = eksponen sehingga nilai = dg·10^(*e10). min_e = eksponen subnormal. */
static int pendek(u128 f, int e, int m, int min_e, char *dg, int *e10) {
    BN(r, BN_TAMPIL); BN(sk, BN_TAMPIL); BN(mp, BN_TAMPIL); BN(mm, BN_TAMPIL); BN(t, BN_TAMPIL);
    int genap = (f & 1) == 0, bawah_rapat = f == ((u128)1 << m) && e > min_e;
    int geser = bawah_rapat ? 2 : 1;
    bn_u128(&r, f);
    if (e >= 0) {
        bn_kiri(&r, e + geser); bn_u64(&sk, (u64)1 << geser);
        bn_u64(&mp, 1); bn_kiri(&mp, e + geser - 1); bn_u64(&mm, 1); bn_kiri(&mm, e);
    } else {
        bn_kiri(&r, geser); bn_u64(&sk, 1); bn_kiri(&sk, geser - e);
        bn_u64(&mp, (u64)1 << (geser - 1)); bn_u64(&mm, 1);
    }
    /* k ≈ ceil(log10 nilai) dari bawah: floor((msb + e)·log10 2) + 1, dinaikkan sesudah skala kalau kurang */
    int k = (int)(((long long)(puncak128(f) + e) * 646456993LL) >> 31) + 1;
    if (k >= 0) bn_pangkat10(&sk, k);
    else { bn_pangkat10(&r, -k); bn_pangkat10(&mp, -k); bn_pangkat10(&mm, -k); }
    for (;;) {
        bn_tambah(&t, &r, &mp);
        int c = bn_banding(&t, &sk);
        if (genap ? c < 0 : c <= 0) break;
        bn_kali_kecil(&sk, 10); k++;
    }
    int L = 0;
    for (;;) {
        bn_kali_kecil(&r, 10); bn_kali_kecil(&mp, 10); bn_kali_kecil(&mm, 10);
        int d = 0;
        while (bn_banding(&r, &sk) >= 0) { bn_kurang(&r, &sk); d++; }
        int c1 = bn_banding(&r, &mm);
        bn_tambah(&t, &r, &mp);
        int c2 = bn_banding(&t, &sk);
        int tc1 = genap ? c1 <= 0 : c1 < 0, tc2 = genap ? c2 >= 0 : c2 > 0;
        if (!tc1 && !tc2) { dg[L++] = (char)('0' + d); continue; }
        if (tc1 && tc2) {
            bn_tambah(&t, &r, &r);
            if (bn_banding(&t, &sk) >= 0) d++;
        } else if (tc2) d++;
        dg[L++] = (char)('0' + d);
        break;
    }
    *e10 = k - L;
    return L;
}

/* Tampil sig·2^e bertanda berlebar m/w (sig termasuk bit tersembunyi; `khusus` sudah ditangani pemanggil). */
static int tampil_umum(int tanda, u128 f, int e, int m, int min_e, char *p) {
    int n = 0;
    if (tanda) p[n++] = '-';
    int bulat = !f || e >= 0 || (-e < 128 && !(f & (((u128)1 << -e) - 1)));
    if (bulat) {
        if (!f) p[n++] = '0';
        else if (e <= 0) {
            BN(b, BN_TAMPIL);
            bn_u128(&b, f >> -e);
            n += bn_digit(&b, p + n);
        } else {
            BN(b, BN_TAMPIL);
            bn_u128(&b, f);
            bn_kiri(&b, e);
            n += bn_digit(&b, p + n);
        }
        p[n++] = '.'; p[n++] = '0';
        return n;
    }
    char dg[64];
    int e10, L = pendek(f, e, m, min_e, dg, &e10);
    return n + posisional_teks(dg, L, e10, p + n);
}

/* `f128` dari pola bitnya; penyangga paling sedikit JRG_TAMPIL_F128_MAKS. */
u64 jrg_tampil_f128(u128 bit, char *p) {
    int tanda = (int)(bit >> 127), be = (int)((bit >> 112) & 0x7fff);
    u128 f = bit & (((u128)1 << 112) - 1);
    if (be == 0x7fff) return (u64)khusus(tanda, f != 0, p);
    return (u64)tampil_umum(tanda, be ? f | ((u128)1 << 112) : f, be ? be - 16495 : -16494, 112, -16494, p);
}

/* Jalur Burger-Dybvig atas `f64` — cuma untuk uji_tampil128 (pembanding Ryu), dibuang linker kalau tak dipakai. */
u64 jrg_tampil_f64_bd(double v, char *p) {
    BitD b = { .d = v };
    int tanda = (int)(b.u >> 63), be = (int)((b.u >> 52) & 0x7ff);
    u64 f = b.u & ((1ULL << 52) - 1);
    if (be == 0x7ff) return (u64)khusus(tanda, f != 0, p);
    return (u64)tampil_umum(tanda, be ? f | (1ULL << 52) : f, be ? be - 1075 : -1074, 52, -1074, p);
}

/* Burger-Dybvig atas `f32` — cuma untuk uji_tampil128 (pembanding Ryu `f2d`). */
u64 jrg_tampil_f32_bd(float v, char *p) {
    BitF b = { .f = v };
    int tanda = (int)(b.u >> 31), be = (int)((b.u >> 23) & 0xff);
    u32 f = b.u & ((1u << 23) - 1);
    if (be == 0xff) return (u64)khusus(tanda, f != 0, p);
    return (u64)tampil_umum(tanda, be ? f | (1u << 23) : f, be ? be - 150 : -149, 23, -149, p);
}

/* ABI penunjuk (lihat pecahan128.c): pola bit dibaca dari `*bit`. */
u64 jrg_tampil_f128_p(const u128 *bit, char *p) { return jrg_tampil_f128(*bit, p); }

/* `{:.N}` atas `f128`: aturan `jrg_desimal_f64` (nilai tepat m·2^e × 10^N, dibagi 2^-e, setengah-genap; nol negatif
 * bertanda), digit langsung ke penyangga pemanggil. N <= JRG_DESIMAL_F128_N_MAKS (sesudahnya selalu nol: nilai tepat
 * paling banyak 16 494 desimal); penyangga paling sedikit JRG_DESIMAL_F128_MAKS. */
#define JRG_DESIMAL_F128_N_MAKS 16500
#define JRG_DESIMAL_F128_MAKS (JRG_DESIMAL_F128_N_MAKS + 4940)
#define BN_DESIMAL 1800
u64 jrg_desimal_f128_p(const u128 *bitp, int nd, char *p) {
    u128 bit = *bitp;
    int tanda = (int)(bit >> 127), be = (int)((bit >> 112) & 0x7fff);
    u128 f = bit & (((u128)1 << 112) - 1);
    if (be == 0x7fff) return (u64)khusus(tanda, f != 0, p);
    int n = 0;
    if (tanda) p[n++] = '-';
    u128 m = be ? f | ((u128)1 << 112) : f;
    int e = be ? be - 16495 : -16494;
    char *dg = p + n;
    int L;
    BN(q, BN_DESIMAL);
    if (!m) { dg[0] = '0'; L = 1; for (int i = 0; i < nd; i++) dg[L++] = '0'; }
    else if (e >= 0) {
        bn_u128(&q, m);
        bn_kiri(&q, e);
        L = bn_digit(&q, dg);
        for (int i = 0; i < nd; i++) dg[L++] = '0';
    } else {
        bn_u128(&q, m);
        bn_pangkat10(&q, nd);
        int k = -e, limb = k / 32, bit32 = k % 32, ls = (k - 1) / 32;
        u32 sb = (u32)1 << ((k - 1) % 32), di = ls < q.n ? q.d[ls] : 0;
        int atas = (di & sb) != 0, bawah = (di & (sb - 1)) != 0;
        for (int i = 0; i < ls && i < q.n && !bawah; i++) bawah = q.d[i] != 0;
        int rn = 0;
        for (int i = limb; i < q.n; i++) {
            u32 lo = q.d[i] >> bit32, hi = (bit32 && i + 1 < q.n) ? q.d[i + 1] << (32 - bit32) : 0;
            q.d[rn++] = lo | hi;
        }
        q.n = rn;
        while (q.n && !q.d[q.n - 1]) q.n--;
        if ((atas && bawah) || (atas && !bawah && q.n && (q.d[0] & 1))) {
            int i = 0;
            while (i < q.n && ++q.d[i] == 0) i++;
            if (i == q.n) q.d[q.n++] = 1;
        }
        L = bn_digit(&q, dg);
        if (L < nd + 1) {
            int g = nd + 1 - L;
            for (int i = L - 1; i >= 0; i--) dg[i + g] = dg[i];
            for (int i = 0; i < g; i++) dg[i] = '0';
            L += g;
        }
    }
    if (nd) {
        for (int i = L - 1; i >= L - nd; i--) dg[i + 1] = dg[i];
        dg[L - nd] = '.';
        L++;
    }
    return (u64)(n + L);
}

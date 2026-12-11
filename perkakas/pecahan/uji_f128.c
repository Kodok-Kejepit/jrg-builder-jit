/* Harness `src/llvm/pecahan128.c` lawan oracle libgcc (`+ - * /`, konversi) dan libquadmath (`sqrtq`, `fmaq`,
 * pembulatan): pembulatan IEEE ke terdekat-genap unik, jadi hasil yang benar sama bit demi bit. Jalankan lewat
 * `sh perkakas/pecahan/uji_f128.sh [jumlah]` (x86_64 Linux dengan gcc/libquadmath). */
#include <quadmath.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned __int128 u128;
typedef __int128 i128;
typedef unsigned long long u64;

u128 jrg_f128_add(u128, u128), jrg_f128_sub(u128, u128), jrg_f128_mul(u128, u128), jrg_f128_div(u128, u128);
u128 jrg_f128_sqrt(u128), jrg_f128_fma(u128, u128, u128);
u128 jrg_f128_trunc(u128), jrg_f128_floor(u128), jrg_f128_ceil(u128), jrg_f128_round(u128);
u128 jrg_f128_dari_f64(double), jrg_f128_dari_f32(float), jrg_f128_dari_i128(i128), jrg_f128_dari_u128(u128);
double jrg_f128_ke_f64(u128);
float jrg_f128_ke_f32(u128);
i128 jrg_f128_ke_i128(u128, int *);
int jrg_f128_banding(u128, u128);

static u64 kunci = 0x9E3779B97F4A7C15ULL;
static u64 acak(void) { kunci ^= kunci << 13; kunci ^= kunci >> 7; kunci ^= kunci << 17; return kunci; }

static u128 bit(__float128 q) { u128 b; memcpy(&b, &q, 16); return b; }
static __float128 qf(u128 b) { __float128 q; memcpy(&q, &b, 16); return q; }
static int adalah_nan(u128 b) { return ((b >> 112) & 0x7fff) == 0x7fff && (b << 16); }

static const u128 TEPI[] = {
    0, (u128)1 << 127, 1, ((u128)1 << 112) - 1, (u128)1 << 112, ((u128)0x7ffe << 112) | (((u128)1 << 112) - 1),
    (u128)0x7fff << 112, ((u128)0x7fff << 112) | ((u128)1 << 111), (u128)0x3fff << 112, (u128)0x3ffe << 112,
    ((u128)0x3fff << 112) | 1, ((u128)0x3ffe << 112) | (((u128)1 << 112) - 1),
};
#define N_TEPI (sizeof TEPI / sizeof TEPI[0])

/* Kelas nilai: bit acak, eksponen dekat 1, subnormal, tepi bertanda acak. */
static u128 nilai(void) {
    u128 r = ((u128)acak() << 64) | acak();
    switch (acak() % 6) {
    case 0: return r;
    case 1: case 2: { u128 e = 0x3fff - 40 + acak() % 80; return (r & (((u128)1 << 112) - 1)) | (e << 112) | (r & ((u128)1 << 127)); }
    case 3: return r & ((((u128)1 << 112) - 1) | ((u128)1 << 127));
    case 4: return TEPI[acak() % N_TEPI] ^ (r & ((u128)1 << 127));
    default: { u128 e = acak() % 0x7fff; return (r & (((u128)1 << 112) - 1)) | (e << 112) | (r & ((u128)1 << 127)); }
    }
}

static long gagal;
static void lapor(const char *op, u128 a, u128 b, u128 dapat, u128 harus) {
    if (dapat == harus || (adalah_nan(dapat) && adalah_nan(harus))) return;
    if (++gagal <= 12)
        printf("BEDA %s a=%016llx%016llx b=%016llx%016llx dapat=%016llx%016llx harus=%016llx%016llx\n", op,
            (u64)(a >> 64), (u64)a, (u64)(b >> 64), (u64)b, (u64)(dapat >> 64), (u64)dapat, (u64)(harus >> 64), (u64)harus);
}

int main(int argc, char **argv) {
    long n = argc > 1 ? atol(argv[1]) : 1000000;
    for (long i = 0; i < n; i++) {
        u128 a = nilai(), b = nilai(), c = nilai();
        if (acak() % 4 == 0) b = (a ^ ((u128)1 << 127)) ^ (acak() % 8);   /* pembatalan */
        __float128 qa = qf(a), qb = qf(b), qc = qf(c);
        lapor("add", a, b, jrg_f128_add(a, b), bit(qa + qb));
        lapor("sub", a, b, jrg_f128_sub(a, b), bit(qa - qb));
        lapor("mul", a, b, jrg_f128_mul(a, b), bit(qa * qb));
        lapor("div", a, b, jrg_f128_div(a, b), bit(qa / qb));
        lapor("sqrt", a, 0, jrg_f128_sqrt(a), bit(sqrtq(qa)));
        lapor("fma", a, b, jrg_f128_fma(a, b, c), bit(fmaq(qa, qb, qc)));
        lapor("trunc", a, 0, jrg_f128_trunc(a), bit(truncq(qa)));
        lapor("floor", a, 0, jrg_f128_floor(a), bit(floorq(qa)));
        lapor("ceil", a, 0, jrg_f128_ceil(a), bit(ceilq(qa)));
        lapor("round", a, 0, jrg_f128_round(a), bit(roundq(qa)));
        double d = jrg_f128_ke_f64(a), dh = (double)qa;
        u64 du, dhu; memcpy(&du, &d, 8); memcpy(&dhu, &dh, 8);
        lapor("ke_f64", a, 0, du, (d != d && dh != dh) ? du : dhu);
        float f = jrg_f128_ke_f32(a), fh = (float)qa;
        unsigned fu, fhu; memcpy(&fu, &f, 4); memcpy(&fhu, &fh, 4);
        lapor("ke_f32", a, 0, fu, (f != f && fh != fh) ? fu : fhu);
        u64 r = acak(); double rd; memcpy(&rd, &r, 8);
        lapor("dari_f64", r, 0, jrg_f128_dari_f64(rd), bit((__float128)rd));
        float rf; unsigned r32 = (unsigned)r; memcpy(&rf, &r32, 4);
        lapor("dari_f32", r32, 0, jrg_f128_dari_f32(rf), bit((__float128)rf));
        i128 vi = (i128)(((u128)acak() << 64) | acak()) >> (acak() % 128);
        lapor("dari_i128", (u128)vi, 0, jrg_f128_dari_i128(vi), bit((__float128)vi));
        lapor("dari_u128", (u128)vi, 0, jrg_f128_dari_u128((u128)vi), bit((__float128)(u128)vi));
        int st; i128 ki = jrg_f128_ke_i128(a, &st);
        if (!adalah_nan(a) && ((a >> 112) & 0x7fff) != 0x7fff && fabsq(qa) < 1.7e38Q)
            lapor("ke_i128", a, 0, st ? (u128)-1 : (u128)ki, (u128)(i128)qa);
        int ch = jrg_f128_banding(a, b);
        int hh = (adalah_nan(a) || adalah_nan(b)) ? 2 : (qa < qb ? -1 : (qa > qb ? 1 : 0));
        lapor("banding", a, b, (u128)(i128)ch, (u128)(i128)hh);
    }
    printf("%ld kasus, %ld beda\n", n, gagal);
    return gagal != 0;
}

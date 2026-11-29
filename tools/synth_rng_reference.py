"""pg_synth 난수 생성기(SplitMix64로 씨앗을 편 xoshiro256**)의 기준 출력을 만든다.

crates/pg_synth/src/rng.rs의 단위 테스트에 적어 둔 기준값이 여기서 나왔다.
Rust 구현과 따로 짠 Python 구현이므로 두 결과가 같으면 알고리즘을 맞게 옮긴 것이다.

쓰는 법: python tools/synth_rng_reference.py
"""

MASK = (1 << 64) - 1


def splitmix64(state):
    """(새 상태, 출력)을 돌려준다."""
    state = (state + 0x9E3779B97F4A7C15) & MASK
    z = state
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
    return state, z ^ (z >> 31)


def rotl(x, k):
    return ((x << k) | (x >> (64 - k))) & MASK


class Xoshiro256StarStar:
    def __init__(self, seed):
        s = []
        st = seed & MASK
        for _ in range(4):
            st, out = splitmix64(st)
            s.append(out)
        self.s = s

    def next(self):
        s = self.s
        result = (rotl((s[1] * 5) & MASK, 7) * 9) & MASK
        t = (s[1] << 17) & MASK
        s[2] ^= s[0]
        s[3] ^= s[1]
        s[1] ^= s[2]
        s[0] ^= s[3]
        s[2] ^= t
        s[3] = rotl(s[3], 45)
        return result


def main():
    st = 0
    outs = []
    for _ in range(4):
        st, o = splitmix64(st)
        outs.append(o)
    print("splitmix64(seed=0):", ", ".join(f"0x{o:016X}" for o in outs))
    for seed in (0, 1, 0xDEADBEEF):
        g = Xoshiro256StarStar(seed)
        vals = [g.next() for _ in range(5)]
        print(f"xoshiro256**(seed={seed:#x}):", ", ".join(f"0x{v:016X}" for v in vals))


if __name__ == "__main__":
    main()

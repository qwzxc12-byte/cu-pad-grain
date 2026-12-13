"""Verify the independent unordered neighbor-pair diagnostic."""
from collections import Counter, defaultdict
from pathlib import Path
import sys
import unittest

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tools"))
from audit_grain_contacts import contact_table, summarize_contacts


class GrainContacts(unittest.TestCase):
    def test_preserved_merged_and_indeterminate_are_exclusive(self):
        t = np.array([[3, 1024]]*4)
        v = np.ones_like(t, bool)
        w = np.zeros_like(v)
        w[:2, 0] = True
        for prediction, state in (
            (t, "separate"), (t*0+99, "collapsed"), (t*0, "unresolved"),
            (np.array([[3,4],[3,5],[3,5],[3,4]]), "unresolved"),
            (np.array([[3,4],[3,5],[3,5],[3,5]]), "separate")):
            q = summarize_contacts(contact_table(t, prediction, v, w))
            self.assertEqual(q["all"]["n"], 1)
            self.assertEqual(q["weak"][state], 1)
        v[-1, 1] = False
        q = summarize_contacts(contact_table(t, t, v, w))
        self.assertEqual(q["weak"]["n"], 0)
        self.assertEqual(q["short"]["separate"], 1)
        self.assertEqual(q["tiny_neighbor"]["n"], 1)

    def test_no_contact_through_diagonal_or_hole(self):
        a = np.array([[1,1,2], [1,2,2],[2,2,2]])
        v = np.eye(3, dtype=bool)
        self.assertEqual(contact_table(a, a, v, v), [])
        self.assertEqual(contact_table(a.T, a.T, v, v), [])
        with self.assertRaises(ValueError):
            contact_table(a, a, ~v, v.astype("u1"))
        with self.assertRaises(ValueError):
            contact_table(a*0, a, v, v)

    def test_compare_to_independent_scan_on_sparse_ids(self):
        rng = np.random.default_rng(32)
        for _ in range(150):
            shape = tuple(rng.integers(1, 11, size=2))
            t = rng.choice(np.array([1, 2**32-1, 878, 6], np.uint32), size=shape)
            p = rng.integers(0, 4, size=shape, dtype=np.uint32)
            v = rng.random(shape) < .8
            v[0, 0] = True
            w = rng.random(shape) < .3
            per = defaultdict(Counter)
            adj = defaultdict(list)
            for y, x in np.ndindex(shape):
                if not v[y, x]:
                    continue
                a = int(t[y,x])
                per[a][int(p[y,x])] += 1
                for i, j in ((y+1,x), (y,x+1)):
                    if i < shape[0] and j < shape[1] and v[i,j] and t[i,j] != a:
                        adj[tuple(sorted([a, int(t[i,j])]))].append(bool(w[y,x]))

            def dominant(k):
                label, n = per[k].most_common(1)[0]
                return label if n*2 > sum(per[k].values()) else 0

            data = contact_table(t, p, v, w)
            self.assertEqual(sorted(adj), [(row["a"], row["b"]) for row in data])
            for row in data:
                a, b = row["a"], row["b"]
                self.assertEqual((row["sides"], row["weak_sides"]), (len(adj[a,b]), sum(adj[a,b])))
                self.assertEqual((row["first"], row["second"]), (dominant(a), dominant(b)))
                self.assertEqual(row["min_area"], min(sum(per[a].values()), sum(per[b].values())))

"""A learned, symmetric cost for spatially adjacent affinity regions."""
import numpy as np
from scipy.special import expit
from grain_links import _mutual_pairs


def load_cost(item):
    """Only accept the fitted 33-feature, two-hidden-layer decision model."""
    def array(values, shape):
        a = np.asarray(values, dtype=np.float32)
        if a.shape != shape or not np.isfinite(a).all() or (np.abs(a) > 1e6).any():
            raise ValueError("Invalid Cu contact parameters")
        return a

    if not isinstance(item, dict) or set(item) != {"center", "scale", "layers"}:
        raise ValueError("Missing Cu contact model")
    center = array(item["center"], (33,))
    scale = array(item["scale"], (33,))
    if (scale < .01).any():
        raise ValueError("Invalid Cu contact scale")
    layers = [(array(w, (out, inp)), array(b, (out,)))
              for (w, b), (inp, out) in zip(item["layers"], ((33,32),(32,16),(16,1)), strict=True)]
    return center, scale, layers


def variables(a, b, cols, area):
    # Statistics of every observable contact, including evidence at longer reach.
    count, sums = cols[:4], cols[4:8]
    p = sums / np.maximum(1., count)
    n = len(area)
    def group(q):
        return np.bincount(a, weights=q, minlength=n) + np.bincount(b, weights=q, minlength=n)
    perim = group(count[0])
    degree = group(np.ones_like(a))
    total = group(sums[0])
    # A stable, area-independent ordering of an unordered pair.
    x, y = np.where(area[a] <= area[b], a, b), np.where(area[a] <= area[b], b, a)
    features = [*p, *np.log1p(count), *(np.log1p(count[1:]/count[0]))]
    for k in (x, y):
        seen = perim[k]
        other = np.maximum(seen-count[0], 1.)
        features += [np.log1p(area[k]), np.log1p(seen), np.log1p(degree[k]),
                     count[0]/seen, area[k]/(seen*seen), total[k]/seen,
                     (total[k]-sums[0])/other, (seen == count[0]).astype(float)]
    features += [area[x]/area[y], np.log(area[y]/area[x]), count[0]/np.sqrt(area[x]),
                 p[1]-p[0], p[2]-p[1], p[3]-p[2]]
    return np.stack(features, 1).astype(np.float32)


def predict(features, parameters):
    center, scale, layers = parameters
    x = np.clip((features-center)/scale, -5., 5.)
    for i, (weight, bias) in enumerate(layers):
        # Local contractions avoid expensive thread pool fan-out for small graphs.
        x = np.einsum('ij,kj->ik',x,weight) + bias
        if i < len(layers)-1:
            x *= expit(x)
    return expit(x[:,0])


def group_regions(cores, contacts, parameters=None, *, cutoff=.4, balance=0., prior=0., collect=None):
    if contacts is None:
        return cores
    area = np.bincount(cores.ravel())
    n = len(area)
    lookup = np.arange(n)
    u, v, columns = contacts
    for step in range(40):
        touching = columns[0] > 0
        if not touching.any():
            break
        a, b = u[touching], v[touching]
        cols = columns[:, touching]
        lengths, sums = cols[:4], cols[4:8]
        weights = np.array([1., 1., .6, .3])[:,None] * np.minimum(1., lengths/lengths[0])
        avg = np.sum(weights*sums/np.maximum(1., lengths), axis=0)/weights.sum(0)
        smaller = np.minimum(area[a],area[b])
        if collect is not None:
            collect(lookup, step, a, b, cols, area)
        if parameters is not None:
            network = predict(variables(a, b, cols, area), parameters)
            cost = (1-prior)*network + prior*avg
            allowed = cost < cutoff+balance*np.exp(-smaller/3.)
        else:
            cost = avg + .08*np.maximum(0., np.log(smaller/50.))
            allowed = cost < np.where(smaller < 3, .60, .40)
        if not allowed.any():
            break
        left, right = _mutual_pairs(a[allowed], b[allowed], cost[allowed], n)
        change = np.arange(n)
        change[right] = left
        area = np.bincount(change, weights=area, minlength=n)
        lookup = change[lookup]
        x, y = change[u], change[v]
        active = x != y
        x, y = x[active], y[active]
        pairs, idx = np.unique(np.minimum(x,y)*n + np.maximum(x,y), return_inverse=True)
        u, v = np.divmod(pairs, n)
        columns = np.stack([np.bincount(idx, weights=c[active], minlength=len(pairs)) for c in columns])
    return lookup[cores]


def complete(labels, roi):
    from scipy import ndimage
    missing = (labels == 0) & roi
    labels = labels.astype(np.int64, copy=True)
    if missing.any():
        extra, _ = ndimage.label(missing)
        labels[missing] = labels.max() + extra[missing]
    if roi.any():
        labels[roi] = 1 + np.unique(labels[roi], return_inverse=True)[1]
    return labels.astype(np.uint32)

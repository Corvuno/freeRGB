// Fetches release metadata from GitHub at build time and writes
// src/data/release.generated.json. The published site never calls GitHub itself.
// Offline or rate-limited builds keep the previous file (or build without release data).
import { existsSync, mkdirSync, writeFileSync } from "node:fs"
import { fileURLToPath } from "node:url"

const repo = "leotrax3d/freeRGB"
const out = fileURLToPath(new URL("../src/data/release.generated.json", import.meta.url))
const headers = { Accept: "application/vnd.github+json", "User-Agent": "freergb-website-build" }
if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`

async function get(path) {
  const response = await fetch(`https://api.github.com/${path}`, { headers, signal: AbortSignal.timeout(15000) })
  if (!response.ok) throw new Error(`${path}: HTTP ${response.status}`)
  return response.json()
}

try {
  const [releases, info] = await Promise.all([get(`repos/${repo}/releases?per_page=20`), get(`repos/${repo}`)])
  // GitHub does not list releases by date (beta.10 came after beta.9), so sort them.
  const latest = releases
    .filter((r) => !r.draft && /^v\d/.test(r.tag_name))
    .sort((x, y) => y.published_at.localeCompare(x.published_at))[0] ?? null
  // Hardware modules the app can download today, from the published catalog.
  const published = await get(`repos/${repo}/releases/tags/modules`)
  const asset = published.assets.find((a) => a.name === "catalog.json")
  if (!asset) throw new Error("modules release has no catalog.json")
  const catalog = await fetch(asset.browser_download_url, { signal: AbortSignal.timeout(15000) })
  if (!catalog.ok) throw new Error(`catalog.json: HTTP ${catalog.status}`)
  const modules = [...new Set((await catalog.json()).modules.map((m) => m.id))].sort()
  const data = {
    modules,
    fetchedAt: new Date().toISOString(),
    stars: typeof info.stargazers_count === "number" ? info.stargazers_count : null,
    release: latest && {
      tag: latest.tag_name,
      name: latest.name || latest.tag_name,
      url: latest.html_url,
      publishedAt: latest.published_at,
      prerelease: latest.prerelease,
      assets: latest.assets.map((a) => ({
        name: a.name,
        size: a.size,
        url: a.browser_download_url,
        sha256: typeof a.digest === "string" && a.digest.startsWith("sha256:") ? a.digest.slice(7) : null,
      })),
    },
  }
  mkdirSync(new URL("../src/data/", import.meta.url), { recursive: true })
  writeFileSync(out, JSON.stringify(data, null, 2) + "\n")
  console.log(`Release data: ${data.release?.tag ?? "no release"} (${data.release?.assets.length ?? 0} assets)`)
} catch (error) {
  // In CI a missing release would ship a Download page without an installer, so fail loudly.
  if (process.env.CI || process.env.GITHUB_ACTIONS) {
    console.error(`Release data could not be fetched: ${error.message}`)
    process.exit(1)
  }
  console.warn(`Release data not refreshed: ${error.message}.${existsSync(out) ? " Keeping the previous file." : " Building without release data."}`)
}

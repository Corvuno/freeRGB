import { type ReactNode } from "react"
import { Download } from "lucide-react"
import data, { type ReleaseAsset } from "virtual:release"
import { AssetTable } from "@/components/download/AssetTable"
import { CodeBlock } from "@/components/download/CodeBlock"
import { useDetectedOs } from "@/components/download/useDetectedOs"
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@/components/ui/accordion"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { blob, download, linuxCommands } from "@/content/site"
import { cn } from "@/lib/utils"
import { formatBytes, formatDate } from "@/lib/paths"

// Copy used only on this page (rules: header of src/content/site.ts).
const copy = {
  windows: "Windows 10 and 11, 64-bit",
  linux: ".deb for Ubuntu 24.04, Debian 13 or newer",
  downloadWindows: "Download for Windows",
  downloadDeb: "Download .deb",
  appImage: "AppImage for Arch, CachyOS, Fedora and others",
  sourceBuild: "Build from source",
  noInstaller: "This release has no Windows installer.",
  noPackages: "This release has no Linux packages.",
  smartscreenTitle: "Windows says it protected your PC",
  smartscreenText:
    "The installer is not signed with an Authenticode certificate, so Windows does not know the publisher. Check the file as described below. If the checksum matches, choose More info, then Run anyway.",
  upgradeTitle: "Updating from beta.5 to beta.8",
  upgradeText:
    "These versions cannot update themselves. Download the installer once and run it over the existing installation. Your profiles are kept.",
  verifyTitle: "Check the download",
  verifyText: "Compare the SHA-256 checksum of your file with the value here.",
  sigText: "The .sig file is for the built-in updater. You do not need it for a manual install.",
  appImageTitle: "AppImage: starting it and device access",
  appImageText: "Allow the file to run (file manager, Properties, or chmod +x) and open it. freeRGB offers to set up access to your devices.",
  sourceTitle: "Source code",
  filesTitle: "All files in this release",
}

const CLONE_COMMAND = "git clone https://github.com/leotrax3d/freeRGB.git"

const release = data.release
const find = (pattern: RegExp): ReleaseAsset | undefined => release?.assets.find((a) => pattern.test(a.name))
const installer = find(/windows.*setup\.exe$/i)
const deb = find(/\.deb$/i)
const appImage = find(/\.AppImage$/i)
const installerName = installer?.name ?? "freeRGB-<version>-windows-x86_64-setup.exe"

const link = "rounded-sm text-brand-foreground underline-offset-4 hover:underline"

function PlatformCard({ id, title, active, asset, label, missing, children }: {
  id: "windows" | "linux"
  title: string
  active: boolean
  asset: ReleaseAsset | undefined
  label: string
  missing: string
  children?: ReactNode
}) {
  return (
    <Card
      id={id}
      aria-labelledby={`${id}-title`}
      className={cn("flex min-w-0 scroll-mt-24 flex-col items-start rounded-panel p-6 shadow-none md:p-8", active && "border-border-strong")}
    >
      <h2 id={`${id}-title`} className="text-h3">
        {id === "windows" ? "Windows" : "Linux"}
      </h2>
      <p className="mt-1 text-small text-muted-foreground">{title}</p>
      {asset ? (
        <>
          <Button size="lg" variant={active ? "default" : "outline"} className="mt-6 h-12 w-full" asChild>
            <a href={asset.url}>
              <Download aria-hidden />
              {label}
            </a>
          </Button>
          <p className="mt-3 text-small text-subtle-foreground">{formatBytes(asset.size)}</p>
        </>
      ) : (
        <p className="mt-6 text-small text-muted-foreground">{missing}</p>
      )}
      {children}
    </Card>
  )
}

function Item({ value, title, children }: { value: string; title: string; children: ReactNode }) {
  return (
    <AccordionItem value={value} id={value}>
      <AccordionTrigger className="min-h-12 text-left text-body font-medium text-foreground hover:no-underline">{title}</AccordionTrigger>
      <AccordionContent className="space-y-4 pb-5 text-small text-muted-foreground">{children}</AccordionContent>
    </AccordionItem>
  )
}

export function DownloadPage() {
  const os = useDetectedOs()
  return (
    <>
      <div data-reveal="" className="container max-w-3xl pb-10 pt-16 md:pt-24">
        <h1 className="text-h1">{download.title}</h1>
        <p className="mt-5 text-lead text-muted-foreground">{download.lead}</p>
      </div>

      <div className="container max-w-3xl pb-16 md:pb-24">
        {release ? (
          <p className="mb-4 text-small text-subtle-foreground">
            <a className={link} href={release.url}>
              {release.name}
            </a>{" "}
            · <time dateTime={release.publishedAt}>{formatDate(release.publishedAt)}</time>
          </p>
        ) : (
          <p className="mb-4 text-body text-muted-foreground">{download.noRelease}</p>
        )}

        <div className="grid gap-4 sm:grid-cols-2">
          <PlatformCard
            id="windows"
            title={copy.windows}
            active={os !== "linux"}
            asset={installer}
            label={copy.downloadWindows}
            missing={copy.noInstaller}
          />
          <PlatformCard id="linux" title={copy.linux} active={os === "linux"} asset={deb} label={copy.downloadDeb} missing={copy.noPackages}>
            <p className="mt-2 text-small">
              <a className={link} href={appImage?.url ?? `${blob("docs/INSTALL.md")}#linux`}>
                {appImage ? copy.appImage : copy.sourceBuild}
              </a>
            </p>
            {linuxCommands.map((item) => (
              <CodeBlock key={item.label} wrap className="mt-4 w-full" caption={item.label} code={item.command} copyLabel={`Copy command for ${item.label}`} />
            ))}
          </PlatformCard>
        </div>

        <p className="mt-4 text-small text-muted-foreground">
          <strong className="font-semibold text-foreground">{download.betaTitle}</strong> {download.betaText}{" "}
          <a className={link} href={blob("docs/COOLING_SAFETY.md")}>
            {download.betaLink}
          </a>
        </p>

        <Accordion type="multiple" className="mt-10 border-t">
          <Item value="smartscreen" title={copy.smartscreenTitle}>
            <p>{copy.smartscreenText}</p>
          </Item>
          <Item value="upgrade" title={copy.upgradeTitle}>
            <p>{copy.upgradeText}</p>
          </Item>
          <Item value="verify" title={copy.verifyTitle}>
            <p>{copy.verifyText}</p>
            <CodeBlock wrap caption="Windows (PowerShell)" code={`Get-FileHash .\\${installerName} -Algorithm SHA256`} copyLabel="Copy PowerShell command" />
            <CodeBlock wrap caption="Linux" code="sha256sum <file>" copyLabel="Copy Linux command" />
            {[installer, deb, appImage].map(
              (asset) =>
                asset?.sha256 && <CodeBlock key={asset.name} wrap caption={asset.name} code={asset.sha256} copyLabel={`Copy SHA-256 of ${asset.name}`} />,
            )}
            <p>{copy.sigText}</p>
          </Item>
          <Item value="appimage" title={copy.appImageTitle}>
            <p>{copy.appImageText}</p>
          </Item>
          <Item value="source" title={copy.sourceTitle}>
            <CodeBlock wrap code={CLONE_COMMAND} copyLabel="Copy git clone command" />
            <p>
              <a className={link} href={`${blob("docs/INSTALL.md")}`}>
                Build instructions
              </a>
            </p>
          </Item>
          {release && release.assets.length > 0 && (
            <Item value="files" title={copy.filesTitle}>
              <AssetTable assets={release.assets} />
            </Item>
          )}
        </Accordion>
      </div>
    </>
  )
}

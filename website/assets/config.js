/*
 * KoStacon website runtime configuration (v0.8.0).
 *
 * This file is the single place for values that depend on real infrastructure.
 * Every value has an honest default: an empty string means "not configured",
 * and the site then says so instead of inventing links or numbers.
 *
 * See website/README.md for the status JSON contract, CORS requirements and
 * the deployment checklist. Do not put secrets, tokens or private keys here:
 * everything in this file is public.
 */
window.KOSTACON_CONFIG = {
  /* Repository links. issuesUrl is derived as repoUrl + "/issues". */
  repoUrl: "https://github.com/mikky1sCp/KoStacon",
  releasesUrl: "https://github.com/mikky1sCp/KoStacon/releases",

  /*
   * Optional direct download links for the three platform buttons.
   * Leave them empty to send every platform button to releasesUrl.
   * Once the v0.8.0 assets are actually published, set only the ones you want:
   *   windows: releasesUrl + "/download/v0.8.0/kostacon-v0.8.0-x86_64-pc-windows-msvc.msi"
   *   macos:   releasesUrl + "/download/v0.8.0/kostacon-v0.8.0-aarch64-apple-darwin.dmg"
   *   linux:   releasesUrl + "/download/v0.8.0/kostacon_0.8.0_amd64.deb"
   * Only absolute http(s) URLs are accepted; anything else falls back to releasesUrl.
   */
  downloads: {
    windows: "",
    macos: "",
    linux: ""
  },

  /*
   * Public testnet explorer base URL, for example "https://explorer.testnet.kostacon.org".
   * Empty means the site shows a clearly-labelled "not configured yet" state.
   * Set this only after the explorer is deployed and verified reachable.
   */
  explorerUrl: "",

  /*
   * GitHub Discussions URL, for example repoUrl + "/discussions".
   * Empty means the site says Discussions is not available yet. GitHub reported
   * has_discussions=false for mikky1sCp/KoStacon when this site was written;
   * enable Discussions in the repository settings before setting this.
   */
  discussionsUrl: "",

  /*
   * Testnet status page. statusEndpoint may be a same-origin path
   * ("/status.json") or an absolute https URL. Leave empty to show
   * "Monitoring endpoint not configured". Cross-origin endpoints must send
   * Access-Control-Allow-Origin for this site. The JSON contract is documented
   * in website/README.md and in the details section of status.html.
   */
  statusEndpoint: "",
  /* Request timeout in milliseconds (clamped to 1000..60000). */
  statusTimeoutMs: 8000,
  /* Snapshots older than this are labelled stale (clamped to 60000..604800000). */
  statusStaleAfterMs: 900000,
  /* Auto-refresh interval in milliseconds; 0 disables it (minimum 15000 when on). */
  statusRefreshMs: 60000
};

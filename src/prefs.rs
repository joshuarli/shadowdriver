// Firefox preferences written to user.js in the isolated profile.
// These disable telemetry, data reporting, tracking, and other anti-features
// while tuning network and rendering for headless scraping.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub enum PrefValue {
    Bool(bool),
    Int(i64),
    Str(&'static str),
}

impl fmt::Display for PrefValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrefValue::Bool(v) => write!(f, "{v}"),
            PrefValue::Int(v) => write!(f, "{v}"),
            PrefValue::Str(v) => write!(f, "\"{v}\""),
        }
    }
}

pub const FIREFOX_PREFS: &[(&str, PrefValue)] = &[
    ("app.normandy.api_url", PrefValue::Str("")),
    ("app.normandy.enabled", PrefValue::Bool(false)),
    ("app.shield.optoutstudies.enabled", PrefValue::Bool(false)),
    ("app.update.auto", PrefValue::Bool(false)),
    ("app.update.disabledForTesting", PrefValue::Bool(true)),
    ("app.update.enabled", PrefValue::Bool(false)),
    ("browser.cache.disk.enable", PrefValue::Bool(false)),
    ("browser.cache.memory.capacity", PrefValue::Int(262144)),
    ("browser.cache.memory.enable", PrefValue::Bool(true)),
    (
        "browser.crashReports.unsubmittedCheck.autoSubmit2",
        PrefValue::Bool(false),
    ),
    ("browser.discovery.enabled", PrefValue::Bool(false)),
    ("browser.formfill.enable", PrefValue::Bool(false)),
    (
        "browser.newtabpage.activity-stream.enabled",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.feeds.section.highlights",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.feeds.telemetry",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.feeds.topsites",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.section.highlights.includeBookmarks",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.section.highlights.includeVisited",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.showSponsored",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.showSponsoredTopSites",
        PrefValue::Bool(false),
    ),
    (
        "browser.newtabpage.activity-stream.telemetry",
        PrefValue::Bool(false),
    ),
    ("browser.newtabpage.enabled", PrefValue::Bool(false)),
    ("browser.ping-centre.telemetry", PrefValue::Bool(false)),
    (
        "browser.safebrowsing.downloads.enabled",
        PrefValue::Bool(false),
    ),
    (
        "browser.safebrowsing.malware.enabled",
        PrefValue::Bool(false),
    ),
    (
        "browser.safebrowsing.phishing.enabled",
        PrefValue::Bool(false),
    ),
    ("browser.search.update", PrefValue::Bool(false)),
    ("browser.sessionstore.interval", PrefValue::Int(600000)),
    ("browser.sessionstore.privacy_level", PrefValue::Int(2)),
    (
        "browser.sessionstore.resume_from_crash",
        PrefValue::Bool(false),
    ),
    ("browser.shell.checkDefaultBrowser", PrefValue::Bool(false)),
    ("browser.startup.homepage", PrefValue::Str("about:blank")),
    (
        "browser.startup.homepage_override.mstone",
        PrefValue::Str("ignore"),
    ),
    (
        "browser.tabs.crashReporting.sendReport",
        PrefValue::Bool(false),
    ),
    ("browser.tabs.warnOnClose", PrefValue::Bool(false)),
    ("browser.tabs.warnOnCloseOtherTabs", PrefValue::Bool(false)),
    ("browser.tabs.warnOnOpen", PrefValue::Bool(false)),
    ("browser.warnOnQuit", PrefValue::Bool(false)),
    // Suppress "translate this page?" and other onboarding.
    ("browser.translations.enable", PrefValue::Bool(false)),
    ("browser.ml.enable", PrefValue::Bool(false)),
    ("browser.contentblocking.introCount", PrefValue::Int(99)),
    // Don't generate page thumbnails.
    (
        "browser.pagethumbnails.capturing_disabled",
        PrefValue::Bool(true),
    ),
    // Don't unload tabs on low memory.
    ("browser.tabs.unloadOnLowMemory", PrefValue::Bool(false)),
    // Allow background focus for automation.
    ("focusmanager.testmode", PrefValue::Bool(true)),
    ("places.semanticHistory.featureGate", PrefValue::Bool(false)),
    (
        "browser.urlbar.speculativeConnect.enabled",
        PrefValue::Bool(false),
    ),
    ("browser.urlbar.suggest.engines", PrefValue::Bool(false)),
    ("browser.urlbar.suggest.openpage", PrefValue::Bool(false)),
    (
        "browser.urlbar.suggest.quickactions",
        PrefValue::Bool(false),
    ),
    (
        "browser.urlbar.suggest.recentsearches",
        PrefValue::Bool(false),
    ),
    ("browser.urlbar.suggest.topsites", PrefValue::Bool(false)),
    ("content.notify.interval", PrefValue::Int(100000)),
    (
        "datareporting.healthreport.uploadEnabled",
        PrefValue::Bool(false),
    ),
    (
        "datareporting.policy.dataSubmissionEnabled",
        PrefValue::Bool(false),
    ),
    (
        "datareporting.sessions.current.clean",
        PrefValue::Bool(true),
    ),
    ("dom.ipc.processPrelaunch.enabled", PrefValue::Bool(false)),
    ("dom.push.enabled", PrefValue::Bool(true)),
    ("dom.push.connection.enabled", PrefValue::Bool(false)),
    ("dom.security.https_only_mode", PrefValue::Bool(true)),
    ("dom.serviceWorkers.enabled", PrefValue::Bool(true)),
    ("dom.webdriver.enabled", PrefValue::Bool(false)),
    // Prevent slow-script and successive-dialog dialogs from blocking the crawl.
    ("dom.max_chrome_script_run_time", PrefValue::Int(0)),
    ("dom.max_script_run_time", PrefValue::Int(0)),
    ("dom.successive_dialog_time_limit", PrefValue::Int(0)),
    // Don't report or kill hung content processes.
    ("dom.ipc.reportProcessHangs", PrefValue::Bool(false)),
    // Don't deprioritize background content processes.
    (
        "dom.ipc.processPriorityManager.enabled",
        PrefValue::Bool(false),
    ),
    // Disable navigation rate limit.
    (
        "dom.navigation.navigationRateLimit.count",
        PrefValue::Int(0),
    ),
    ("extensions.blocklist.enabled", PrefValue::Bool(false)),
    (
        "extensions.formautofill.addresses.enabled",
        PrefValue::Bool(false),
    ),
    (
        "extensions.formautofill.creditCards.enabled",
        PrefValue::Bool(false),
    ),
    ("extensions.getAddons.cache.enabled", PrefValue::Bool(false)),
    ("extensions.pocket.enabled", PrefValue::Bool(false)),
    ("extensions.update.enabled", PrefValue::Bool(false)),
    ("general.autoScroll", PrefValue::Bool(false)),
    ("general.smoothScroll", PrefValue::Bool(false)),
    ("general.useragent.locale", PrefValue::Str("en-US")),
    ("gfx.webrender.all", PrefValue::Bool(false)),
    ("gfx.webrender.software", PrefValue::Bool(false)),
    ("intl.accept_languages", PrefValue::Str("en-US,en")),
    ("layers.acceleration.disabled", PrefValue::Bool(false)),
    ("layout.spellcheckDefault", PrefValue::Int(0)),
    ("media.autoplay.default", PrefValue::Int(0)),
    ("media.gmp-manager.updateEnabled", PrefValue::Bool(false)),
    ("media.gmp-provider.enabled", PrefValue::Bool(false)),
    ("media.hardwaremediakeys.enabled", PrefValue::Bool(false)),
    // Prevent WebRTC from leaking the real IP address behind a proxy.
    (
        "media.peerconnection.ice.default_address_only",
        PrefValue::Bool(true),
    ),
    (
        "media.videocontrols.picture-in-picture.video-toggle.enabled",
        PrefValue::Bool(false),
    ),
    (
        "network.captive-portal-service.enabled",
        PrefValue::Bool(false),
    ),
    (
        "network.connectivity-service.enabled",
        PrefValue::Bool(false),
    ),
    ("network.dns.disablePrefetch", PrefValue::Bool(true)),
    ("network.dns.echconfig.enabled", PrefValue::Bool(true)),
    ("network.dns.max_high_priority_threads", PrefValue::Int(8)),
    ("network.http.http3.enabled", PrefValue::Bool(true)),
    (
        "network.http.max-persistent-connections-per-server",
        PrefValue::Int(10),
    ),
    (
        "network.http.pacing.requests.enabled",
        PrefValue::Bool(false),
    ),
    ("network.http.prompt-temp-redirect", PrefValue::Bool(false)),
    ("network.http.speculative-parallel-limit", PrefValue::Int(0)),
    ("network.manage-offline-status", PrefValue::Bool(false)),
    ("network.predictor.enabled", PrefValue::Bool(false)),
    ("network.prefetch-next", PrefValue::Bool(false)),
    ("network.ssl_tokens_cache_capacity", PrefValue::Int(32768)),
    ("network.trr.mode", PrefValue::Int(5)),
    ("nglayout.initialpaint.delay", PrefValue::Int(0)),
    (
        "permissions.default.desktop-notification",
        PrefValue::Int(0),
    ),
    ("privacy.clearOnShutdown_v2.formdata", PrefValue::Bool(true)),
    (
        "privacy.globalprivacycontrol.enabled",
        PrefValue::Bool(false),
    ),
    (
        "privacy.globalprivacycontrol.functionality.enabled",
        PrefValue::Bool(false),
    ),
    ("privacy.resistFingerprinting", PrefValue::Bool(false)),
    (
        "privacy.trackingprotection.cryptomining.enabled",
        PrefValue::Bool(true),
    ),
    (
        "privacy.trackingprotection.emailtracking.pbmode.enabled",
        PrefValue::Bool(false),
    ),
    ("privacy.trackingprotection.enabled", PrefValue::Bool(true)),
    (
        "privacy.trackingprotection.fingerprinting.enabled",
        PrefValue::Bool(true),
    ),
    (
        "privacy.trackingprotection.pbmode.enabled",
        PrefValue::Bool(false),
    ),
    (
        "privacy.trackingprotection.socialtracking.enabled",
        PrefValue::Bool(true),
    ),
    ("signon.autofillForms", PrefValue::Bool(false)),
    (
        "signon.management.page.breach-alerts.enabled",
        PrefValue::Bool(false),
    ),
    ("signon.rememberSignons", PrefValue::Bool(false)),
    ("startup.homepage_welcome_url", PrefValue::Str("")),
    (
        "startup.homepage_welcome_url.additional",
        PrefValue::Str(""),
    ),
    ("toolkit.coverage.endpoint.base", PrefValue::Str("")),
    ("toolkit.coverage.opt-out", PrefValue::Bool(true)),
    ("toolkit.telemetry.archive.enabled", PrefValue::Bool(false)),
    ("toolkit.telemetry.bhrPing.enabled", PrefValue::Bool(false)),
    ("toolkit.telemetry.coverage.opt-out", PrefValue::Bool(true)),
    ("toolkit.telemetry.enabled", PrefValue::Bool(false)),
    (
        "toolkit.telemetry.firstShutdownPing.enabled",
        PrefValue::Bool(false),
    ),
    (
        "toolkit.telemetry.newProfilePing.enabled",
        PrefValue::Bool(false),
    ),
    (
        "toolkit.telemetry.reportingpolicy.firstRun",
        PrefValue::Bool(false),
    ),
    ("toolkit.telemetry.server", PrefValue::Str("data:,")),
    (
        "toolkit.telemetry.shutdownPingSender.enabled",
        PrefValue::Bool(false),
    ),
    ("toolkit.telemetry.unified", PrefValue::Bool(false)),
    (
        "toolkit.telemetry.updatePing.enabled",
        PrefValue::Bool(false),
    ),
    // System-level hang monitor timeout (0 = disabled).
    ("hangmonitor.timeout", PrefValue::Int(0)),
    // Skip media sanity test on startup.
    ("media.sanity-test.disabled", PrefValue::Bool(true)),
    // No MITM certificate priming.
    (
        "security.certerrors.mitm.priming.enabled",
        PrefValue::Bool(false),
    ),
    // No delay on security notifications.
    ("security.notification_enable_delay", PrefValue::Int(0)),
    // No backup prompts.
    ("browser.backup.enabled", PrefValue::Bool(false)),
    // No system addon or user-agent updates.
    (
        "extensions.systemAddon.update.enabled",
        PrefValue::Bool(false),
    ),
    ("general.useragent.updates.enabled", PrefValue::Bool(false)),
];

/// Write the Firefox preferences to user.js in the profile directory.
/// When http_only is true, HTTPS-Only mode is disabled so the browser does
/// not auto-upgrade HTTP navigations to HTTPS.
pub fn write_prefs(profile_dir: &Path, http_only: bool) -> std::io::Result<()> {
    let user_js = profile_dir.join("user.js");
    let mut f = fs::File::create(user_js)?;
    for (key, val) in FIREFOX_PREFS {
        // When http_only is set, disable HTTPS-Only mode so Firefox doesn't
        // auto-upgrade HTTP requests to HTTPS — exactly what we're trying to
        // avoid with --http-only.
        if http_only && *key == "dom.security.https_only_mode" {
            writeln!(f, "user_pref(\"{key}\", false);")?;
        } else {
            writeln!(f, "user_pref(\"{key}\", {val});")?;
        }
    }
    Ok(())
}

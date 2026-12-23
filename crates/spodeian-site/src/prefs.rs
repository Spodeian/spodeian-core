//! Visitor preferences: what was chosen, how it is stored, and what applies when nothing was.
//!
//! A `None` theme or motion means "no saved choice": [`Preferences::theme_for`] and
//! [`Preferences::motion_for`] then follow the visitor's system.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | browser | worker | native**

use alloc::{format, string::String, vec::Vec};
pub use spodeian_tokens::{ColorblindMode, FontScale, MotionPreference, ThemeMode};

/// Name of the cookie that shares preferences between a domain's apps.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
pub const COOKIE_NAME: &str = "sk-prefs";

/// CustomEvent fired on `window` whenever preferences are applied to the document.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
pub const PREFS_EVENT: &str = "sk-prefs";

/// A visitor's saved choices.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(
    any(feature = "build", feature = "client", feature = "server"),
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct Preferences {
    /// Chosen theme; `None` follows the system.
    pub theme: Option<ThemeMode>,
    /// Dyslexia-friendly type.
    pub dyslexia: bool,
    /// Chosen motion; `None` follows the system.
    pub motion: Option<MotionPreference>,
    /// Text size multiplier.
    pub font_scale: FontScale,
    /// Colour vision adjustment.
    pub colorblind: ColorblindMode,
}

/// What the visitor's system says. The default is a system that says nothing.
///
/// **Stability: Experimental** · **Contexts: const | build | browser | worker | native**
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemPreferences {
    /// `prefers-color-scheme`: `Some(true)` dark, `Some(false)` light.
    pub dark: Option<bool>,
    /// `prefers-contrast: more`, `forced-colors: active` or the OS high-contrast setting.
    pub high_contrast: bool,
    /// `prefers-reduced-motion`.
    pub reduced_motion: bool,
}

const COLORBLIND: [(&str, ColorblindMode); 5] = [
    ("none", ColorblindMode::None),
    ("deut", ColorblindMode::Deuteranopia),
    ("prot", ColorblindMode::Protanopia),
    ("trit", ColorblindMode::Tritanopia),
    ("mono", ColorblindMode::Monochrome),
];

/// The short token written into `data-colorblind` and preference cookies.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn colorblind_str(mode: ColorblindMode) -> &'static str {
    COLORBLIND
        .iter()
        .find(|(_, c)| *c == mode)
        .map_or("none", |(name, _)| *name)
}

/// The key preferences are stored under: `{id}.prefs`.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn storage_key(id: &str) -> String {
    format!("{id}.prefs")
}

fn escape_js_single(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\u003c"),
            _ => out.push(ch),
        }
    }
    out
}

/// Synchronous `<head>` script that applies saved or system preferences before first paint.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn head_script(site: &crate::manifest::SiteManifest) -> String {
    let key = escape_js_single(&storage_key(site.id));
    let cookie = escape_js_single(COOKIE_NAME);
    // With a shared cookie domain, the cookie holds the newest choice on any of the sites.
    let shared = site.ecosystem.is_some_and(|e| !e.cookie_domain.is_empty());
    let default_dark = site.default_theme.is_dark();
    let default_hc = site.default_theme.is_high_contrast();
    format!(
        "(function(){{try{{\
         var r=document.documentElement,raw='';\
         try{{raw=localStorage.getItem('{key}')||'';}}catch(_){{}}\
         if(({shared}||!raw)&&document.cookie){{\
           var ps=document.cookie.split(';');\
           for(var i=0;i<ps.length;i++){{\
             var s=ps[i].trim();\
             if(s.indexOf('{cookie}=')===0){{\
               raw=s.slice({}).replace(/%3b/gi,';');\
               if({shared})try{{localStorage.setItem('{key}',raw);}}catch(_){{}}\
               break;\
             }}\
           }}\
         }}\
         var t='',d='',m='',f='',c='',fs=raw.split(';');\
         for(var i=0;i<fs.length;i++){{\
           var p=fs[i].trim(),eq=p.indexOf('=');\
           if(eq<=0)continue;\
           var k=p.slice(0,eq),v=p.slice(eq+1);\
           if(k==='t')t=v;else if(k==='d')d=v;else if(k==='m')m=v;else if(k==='f')f=v;else if(k==='c')c=v;\
         }}\
         if(t!=='dark'&&t!=='light'&&t!=='high-contrast-dark'&&t!=='high-contrast-light'){{\
           var mm=function(q){{return window.matchMedia&&window.matchMedia(q).matches;}};\
           var dk=mm('(prefers-color-scheme: dark)')?true:mm('(prefers-color-scheme: light)')?false:{default_dark};\
           var hc=mm('(prefers-contrast: more)')||mm('(forced-colors: active)')||{default_hc};\
           t=(hc?'high-contrast-':'')+(dk?'dark':'light');\
         }}\
         var mo=(m==='r'||m==='f')?(m==='r'?'reduced':'full'):\
           ((window.matchMedia&&window.matchMedia('(prefers-reduced-motion: reduce)').matches)?'reduced':'full');\
         var n=parseFloat(f),sc=isFinite(n)?Math.min(2,Math.max(0.75,n)):1;\
         var cb=(c==='deut'||c==='prot'||c==='trit'||c==='mono')?c:'none';\
         r.setAttribute('data-theme',t);\
         r.setAttribute('data-dyslexia',d==='1'?'true':'false');\
         r.setAttribute('data-motion',mo);\
         r.setAttribute('data-colorblind',cb);\
         r.style.setProperty('--font-scale',String(sc));\
         }}catch(_){{}}}})();",
        COOKIE_NAME.len() + 1
    )
}

/// Delegated handlers for the shell's controls, so a page needs no wasm for them: buttons with
/// `data-sk-pref="theme"` or `"dyslexia"` change and save a preference, `data-sk-open="<id>"`
/// opens that `<dialog>`, and a link inside a dialog closes it. Pair it with [`head_script`].
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn controls_script(site: &crate::manifest::SiteManifest) -> String {
    let key = escape_js_single(&storage_key(site.id));
    let domain = escape_js_single(site.ecosystem.map_or("", |e| e.cookie_domain));
    let cookie = escape_js_single(COOKIE_NAME);
    format!(
        "(function(){{\
         var d=document,r=d.documentElement,K='{key}',C='{cookie}',D='{domain}',\
         T=['dark','light','high-contrast-dark','high-contrast-light'],\
         N=['Dark','Light','High contrast dark','High contrast light'];\
         function read(){{\
           var m=d.cookie.split('; ').filter(function(s){{return s.indexOf(C+'=')===0;}})[0];\
           if(!D||!m)try{{var v=localStorage.getItem(K);if(v)return v;}}catch(_){{}}\
           return m?m.slice(C.length+1).replace(/%3b/gi,';'):'';\
         }}\
         function write(k,v){{\
           var f=read().split(';').filter(function(s){{return s&&s.split('=')[0]!==k;}});\
           f.push(k+'='+v);var s=f.join(';');\
           try{{localStorage.setItem(K,s);}}catch(_){{}}\
           if(D)d.cookie=C+'='+s.replace(/;/g,'%3B')+'; Domain='+D+'; Path=/; Max-Age=31536000; SameSite=Lax; Secure';\
           window.dispatchEvent(new CustomEvent('{PREFS_EVENT}',{{detail:s}}));\
         }}\
         function sync(){{\
           var on=String(r.getAttribute('data-dyslexia')==='true');\
           d.querySelectorAll('[data-sk-pref=dyslexia]').forEach(function(b){{\
             if(b.getAttribute('aria-pressed')!==on)b.setAttribute('aria-pressed',on);\
           }});\
         }}\
         function say(b,t){{var s=b.parentNode.querySelector('[role=status]');if(s)s.textContent=t;}}\
         d.addEventListener('click',function(e){{\
           var t=e.target.closest?e.target:e.target.parentNode,b=t.closest('[data-sk-pref],[data-sk-open]');\
           if(!b){{var a=t.closest('dialog a');if(a)a.closest('dialog').close();return;}}\
           var open=b.getAttribute('data-sk-open');\
           if(open){{var g=d.getElementById(open);if(g&&!g.open)g.showModal();return;}}\
           if(b.getAttribute('data-sk-pref')==='theme'){{\
             var i=(T.indexOf(r.getAttribute('data-theme'))+1)%T.length;\
             r.setAttribute('data-theme',T[i]);write('t',T[i]);say(b,'Theme: '+N[i]);\
           }}else{{\
             var on=r.getAttribute('data-dyslexia')!=='true';\
             r.setAttribute('data-dyslexia',String(on));write('d',on?'1':'0');sync();\
           }}\
         }});\
         new MutationObserver(sync).observe(r,{{childList:true,subtree:true}});\
         sync();\
         }})();"
    )
}

impl Preferences {
    /// Such as `t=dark;d=1;m=r;f=1.1;c=none`. Unchosen theme and motion are left out.
    #[must_use]
    pub fn encode(&self) -> String {
        let mut fields = Vec::with_capacity(5);
        if let Some(theme) = self.theme {
            fields.push(format!("t={}", theme.as_str()));
        }
        fields.push(format!("d={}", u8::from(self.dyslexia)));
        if let Some(motion) = self.motion {
            let m = match motion {
                MotionPreference::Reduced => "r",
                MotionPreference::Full => "f",
            };
            fields.push(format!("m={m}"));
        }
        fields.push(format!("f={}", self.font_scale.value()));
        if let Some((name, _)) = COLORBLIND.iter().find(|(_, c)| *c == self.colorblind) {
            fields.push(format!("c={name}"));
        }
        fields.join(";")
    }

    /// Reads [`encode`](Self::encode) output, or a cookie value. Never fails: an unknown or
    /// damaged field keeps its default.
    #[must_use]
    pub fn decode(text: &str) -> Self {
        let mut prefs = Self::default();
        for field in text.replace("%3B", ";").replace("%3b", ";").split(';') {
            let Some((key, value)) = field.trim().split_once('=') else {
                continue;
            };
            match key {
                // `ThemeMode::from_str` reads anything unknown as dark, so check it round-trips.
                "t" => {
                    prefs.theme = Some(ThemeMode::from_str(value)).filter(|t| t.as_str() == value);
                }
                "d" => prefs.dyslexia = value == "1",
                "m" => {
                    prefs.motion = match value {
                        "r" => Some(MotionPreference::Reduced),
                        "f" => Some(MotionPreference::Full),
                        _ => None,
                    };
                }
                "f" => {
                    prefs.font_scale = value.parse().map(FontScale::new).unwrap_or_default();
                }
                "c" => {
                    prefs.colorblind = COLORBLIND
                        .iter()
                        .find(|(name, _)| *name == value)
                        .map(|(_, c)| *c)
                        .unwrap_or_default();
                }
                _ => {}
            }
        }
        prefs
    }

    /// A `Set-Cookie` / `document.cookie` string kept for a year. An empty `domain` keeps the
    /// cookie to the current host. `;` would end a cookie value, so it is written as `%3B`.
    #[must_use]
    pub fn cookie_string(&self, domain: &str) -> String {
        let value = self.encode().replace(';', "%3B");
        let domain = if domain.is_empty() {
            String::new()
        } else {
            format!("; Domain={domain}")
        };
        format!("{COOKIE_NAME}={value}{domain}; Path=/; Max-Age=31536000; SameSite=Lax; Secure")
    }

    /// The theme to show: the saved choice, else the system's, else `site_default`.
    #[must_use]
    pub fn theme_for(&self, system: SystemPreferences, site_default: ThemeMode) -> ThemeMode {
        self.theme.unwrap_or_else(|| {
            let dark = system.dark.unwrap_or(site_default.is_dark());
            let contrast = system.high_contrast || site_default.is_high_contrast();
            match (dark, contrast) {
                (true, false) => ThemeMode::Dark,
                (false, false) => ThemeMode::Light,
                (true, true) => ThemeMode::HighContrastDark,
                (false, true) => ThemeMode::HighContrastLight,
            }
        })
    }

    /// The motion to use: the saved choice, else the system's.
    #[must_use]
    pub fn motion_for(&self, system: SystemPreferences) -> MotionPreference {
        self.motion.unwrap_or(if system.reduced_motion {
            MotionPreference::Reduced
        } else {
            MotionPreference::Full
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_cycle_themes_in_the_rust_order() {
        let script = controls_script(&crate::manifest::SiteManifest::DEFAULTS);
        assert!(script.contains("T=['dark','light','high-contrast-dark','high-contrast-light']"));
        let mut theme = ThemeMode::Dark;
        for name in ["light", "high-contrast-dark", "high-contrast-light", "dark"] {
            theme = theme.next();
            assert_eq!(theme.as_str(), name);
        }
    }

    const THEMES: [ThemeMode; 4] = [
        ThemeMode::Dark,
        ThemeMode::Light,
        ThemeMode::HighContrastDark,
        ThemeMode::HighContrastLight,
    ];

    #[test]
    fn every_value_of_every_field_survives_encoding() {
        let motions = [
            None,
            Some(MotionPreference::Full),
            Some(MotionPreference::Reduced),
        ];
        for theme in THEMES.map(Some).into_iter().chain([None]) {
            for motion in motions {
                for (_, colorblind) in COLORBLIND {
                    for dyslexia in [false, true] {
                        let prefs = Preferences {
                            theme,
                            dyslexia,
                            motion,
                            font_scale: FontScale::new(1.1),
                            colorblind,
                        };
                        assert_eq!(Preferences::decode(&prefs.encode()), prefs);
                    }
                }
            }
        }
        let chosen = Preferences::decode("t=dark;d=1;m=r;f=1.1;c=none");
        assert_eq!(chosen.encode(), "t=dark;d=1;m=r;f=1.1;c=none");
    }

    #[test]
    fn damaged_input_falls_back_to_defaults() {
        for text in ["", ";;;", "nonsense", "t=sepia;d=yes;m=x;f=huge;c=?", "z=1"] {
            assert_eq!(Preferences::decode(text), Preferences::default(), "{text}");
        }
        assert_eq!(Preferences::decode("f=NaN").font_scale.value(), 1.0);
        assert_eq!(
            Preferences::decode("f=99").font_scale.value(),
            FontScale::MAX
        );
    }

    #[test]
    fn cookie_value_has_no_separator_and_decodes() {
        let prefs = Preferences::decode("t=light;d=1;f=1.25;c=mono");
        let cookie = prefs.cookie_string("example.test");
        let value = cookie
            .split(';')
            .next()
            .and_then(|pair| pair.strip_prefix("sk-prefs="))
            .unwrap();
        assert_eq!(Preferences::decode(value), prefs);
        assert_eq!(Preferences::decode(&value.replace("%3B", "%3b")), prefs);
        assert!(cookie.contains("; Domain=example.test; "));
        assert!(!prefs.cookie_string("").contains("Domain"));
        assert_eq!(storage_key("btw"), "btw.prefs");
    }

    #[test]
    fn unchosen_theme_and_motion_follow_the_system() {
        let none = Preferences::default();
        let silent = SystemPreferences::default();
        for site in THEMES {
            assert_eq!(none.theme_for(silent, site), site);
        }
        let system = |dark, high_contrast| SystemPreferences {
            dark: Some(dark),
            high_contrast,
            reduced_motion: false,
        };
        let site = ThemeMode::Dark;
        assert_eq!(none.theme_for(system(false, false), site), ThemeMode::Light);
        assert_eq!(
            none.theme_for(system(true, false), ThemeMode::Light),
            ThemeMode::Dark
        );
        assert_eq!(
            none.theme_for(system(true, true), site),
            ThemeMode::HighContrastDark
        );
        assert_eq!(
            none.theme_for(system(false, true), site),
            ThemeMode::HighContrastLight
        );
        let chosen = Preferences {
            theme: Some(ThemeMode::Dark),
            motion: Some(MotionPreference::Full),
            ..none
        };
        let loud = SystemPreferences {
            dark: Some(false),
            high_contrast: true,
            reduced_motion: true,
        };
        assert_eq!(chosen.theme_for(loud, site), ThemeMode::Dark);
        assert_eq!(chosen.motion_for(loud), MotionPreference::Full);
        assert_eq!(none.motion_for(loud), MotionPreference::Reduced);
        assert_eq!(none.motion_for(silent), MotionPreference::Full);
    }

    #[test]
    fn head_script_embeds_site_id_cookie_and_default_theme() {
        let site = crate::manifest::SiteManifest {
            id: "demo",
            default_theme: ThemeMode::HighContrastDark,
            ..crate::manifest::SiteManifest::DEFAULTS
        };
        let js = head_script(&site);
        assert!(js.contains("demo.prefs"));
        assert!(js.contains(COOKIE_NAME));
        assert!(js.contains("?false:true"));
        assert!(js.contains("||true"));
        assert!(js.contains("data-theme"));
        assert!(js.contains("data-colorblind"));
    }

    #[test]
    fn a_shared_cookie_wins_over_local_storage() {
        static SHARED: crate::manifest::Ecosystem = crate::manifest::Ecosystem {
            cookie_domain: "example.test",
            hub_url: "https://example.test",
            entries: &[],
        };
        let mut site = crate::manifest::SiteManifest {
            id: "demo",
            ..crate::manifest::SiteManifest::DEFAULTS
        };
        assert!(head_script(&site).contains("if((false||!raw)"));
        site.ecosystem = Some(&SHARED);
        let js = head_script(&site);
        assert!(js.contains("if((true||!raw)"));
        assert!(js.contains("localStorage.setItem('demo.prefs',raw)"));
        assert!(controls_script(&site).contains("if(!D||!m)"));
    }
}

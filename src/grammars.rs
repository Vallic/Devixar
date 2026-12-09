//! Grammars GPUI Kit does not bundle, registered with its highlighter at
//! startup: XML, SCSS, Terraform/HCL, Twig, VCL (Varnish), Dockerfile,
//! nginx and INI.

use gpui_kit::component::highlighter::{LanguageConfig, LanguageRegistry};

const HCL_HIGHLIGHTS: &str = include_str!("../assets/grammars/hcl-highlights.scm");
const VCL_HIGHLIGHTS: &str = include_str!("../assets/grammars/vcl-highlights.scm");
const NGINX_HIGHLIGHTS: &str = include_str!("../assets/grammars/nginx-highlights.scm");

/// A Dockerfile's RUN commands are shell; each is parsed on its own, line
/// continuations included.
const DOCKERFILE_INJECTIONS: &str = r#"((shell_command) @injection.content
 (#set! injection.language "bash"))"#;

/// Twig's text between tags is HTML, parsed as one document across the tags.
const TWIG_INJECTIONS: &str = r#"((content) @injection.content
 (#set! injection.language "html")
 (#set! injection.combined))"#;

/// The SCSS grammar is a superset of CSS, and its own query only covers what
/// SCSS adds, so CSS's comes first.
fn scss_highlights() -> String {
    let css = LanguageRegistry::singleton()
        .language("css")
        .map(|c| c.highlights.to_string())
        .unwrap_or_default();
    format!("{css}\n{}", tree_sitter_scss::HIGHLIGHTS_QUERY)
}

fn configs() -> Vec<(&'static str, LanguageConfig)> {
    vec![
        (
            "xml",
            LanguageConfig::new(
                "xml",
                tree_sitter_xml::LANGUAGE_XML.into(),
                vec![],
                tree_sitter_xml::XML_HIGHLIGHT_QUERY,
                "",
                "",
            ),
        ),
        (
            "scss",
            LanguageConfig::new(
                "scss",
                tree_sitter_scss::language(),
                vec![],
                &scss_highlights(),
                "",
                "",
            ),
        ),
        (
            "hcl",
            LanguageConfig::new(
                "hcl",
                tree_sitter_hcl::LANGUAGE.into(),
                vec![],
                HCL_HIGHLIGHTS,
                "",
                "",
            ),
        ),
        (
            "twig",
            LanguageConfig::new(
                "twig",
                tree_sitter_twig::LANGUAGE.into(),
                vec!["html".into()],
                tree_sitter_twig::HIGHLIGHT_QUERY,
                TWIG_INJECTIONS,
                "",
            ),
        ),
        (
            "vcl",
            LanguageConfig::new(
                "vcl",
                tree_sitter_vcl::LANGUAGE.into(),
                vec![],
                VCL_HIGHLIGHTS,
                "",
                "",
            ),
        ),
        (
            "dockerfile",
            LanguageConfig::new(
                "dockerfile",
                arborium_dockerfile::language().into(),
                vec!["bash".into()],
                arborium_dockerfile::HIGHLIGHTS_QUERY,
                DOCKERFILE_INJECTIONS,
                "",
            ),
        ),
        (
            "nginx",
            LanguageConfig::new(
                "nginx",
                tree_sitter_nginx::LANGUAGE.into(),
                vec![],
                NGINX_HIGHLIGHTS,
                "",
                "",
            ),
        ),
        (
            "ini",
            LanguageConfig::new(
                "ini",
                tree_sitter_ini::LANGUAGE.into(),
                vec![],
                tree_sitter_ini::HIGHLIGHTS_QUERY,
                "",
                "",
            ),
        ),
    ]
}

pub fn register() {
    let registry = LanguageRegistry::singleton();
    for (name, config) in configs() {
        // A query that does not fit its grammar would break highlighting
        // for the language; plain text is better.
        let ok = config
            .language
            .as_ref()
            .is_some_and(|language| tree_sitter::Query::new(language, &config.highlights).is_ok());
        if ok {
            registry.register(name, &config);
        } else {
            log::warn!("highlighting for {name} is off: its query does not match the grammar");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::configs;

    #[test]
    fn queries_compile() {
        for (name, config) in configs() {
            let language = config.language.expect(name);
            if let Err(err) = tree_sitter::Query::new(&language, &config.highlights) {
                panic!("{name}: {err}");
            }
            if !config.injections.is_empty()
                && let Err(err) = tree_sitter::Query::new(&language, &config.injections)
            {
                panic!("{name} injections: {err}");
            }
        }
    }

    /// The grammars parse real files without errors.
    #[test]
    fn parses_samples() {
        let samples: [(&str, tree_sitter::Language, &str); 6] = [
            ("scss", tree_sitter_scss::language(), SCSS_SAMPLE),
            ("twig", tree_sitter_twig::LANGUAGE.into(), TWIG_SAMPLE),
            ("vcl", tree_sitter_vcl::LANGUAGE.into(), VCL_SAMPLE),
            (
                "dockerfile",
                arborium_dockerfile::language().into(),
                DOCKERFILE_SAMPLE,
            ),
            ("nginx", tree_sitter_nginx::LANGUAGE.into(), NGINX_SAMPLE),
            ("ini", tree_sitter_ini::LANGUAGE.into(), INI_SAMPLE),
        ];
        for (name, language, text) in samples {
            let mut parser = tree_sitter::Parser::new();
            parser.set_language(&language).unwrap();
            let tree = parser.parse(text, None).unwrap();
            assert!(
                !tree.root_node().has_error(),
                "{name}: {}",
                tree.root_node().to_sexp()
            );
        }
    }

    pub(crate) const DOCKERFILE_SAMPLE: &str = r#"# syntax=docker/dockerfile:1
FROM php:8.3-fpm AS base
ARG APP_ENV=prod
ENV COMPOSER_HOME=/tmp \
    PATH="/app/vendor/bin:$PATH"
RUN apt-get update && \
    apt-get install -y git unzip \
 && rm -rf /var/lib/apt/lists/*
COPY --from=composer:2 /usr/bin/composer /usr/bin/composer
WORKDIR /app
EXPOSE 9000
CMD ["php-fpm"]
"#;

    pub(crate) const SCSS_SAMPLE: &str = r#"@use "sass:math";
@import "variables";

$gutter: 1rem;
%button-base { padding: 0.5rem 1rem; }

@mixin respond($size) {
  @media (min-width: map-get($breakpoints, $size)) { @content; }
}

@function rem($px) { @return math.div($px, 16px) * 1rem; }

.card {
  margin: rem(24px) auto;
  color: rgba(#000, 0.8) !important;
  &:hover, &.is-active { color: darken($primary, 10%); }
  &__title { font-size: $size * 1.2; }
  @include respond(large) { width: calc(100% - 2rem); }
  @each $name, $value in $sizes {
    .w-#{$name} { max-width: $value; }
  }
  @if $theme == dark { background: #111; } @else { background: white; }
}
"#;

    pub(crate) const NGINX_SAMPLE: &str = r#"server {
    listen 80;
    server_name example.com;
    root /var/www/html/web;
    location / {
        try_files $uri /index.php?$query_string;
    }
    location ~ \.php$ {
        fastcgi_pass unix:/run/php-fpm.sock;
        include fastcgi_params;
    }
}
"#;

    pub(crate) const INI_SAMPLE: &str = "; php.ini\n[PHP]\nmemory_limit = 512M\nerror_reporting = E_ALL\n\n[xdebug]\nxdebug.mode = debug\n";

    pub(crate) const TWIG_SAMPLE: &str = r#"{# Drupal node template #}
{% extends "node.html.twig" %}
{% set classes = ['node', 'node--type-' ~ node.bundle|clean_class] %}
{% block content %}
  <article{{ attributes.addClass(classes) }}>
    {% if label %}
      <h2>{{ label|t }}</h2>
    {% endif %}
    {% for item in items %}
      <li>{{ item.content }}</li>
    {% endfor %}
  </article>
{% endblock %}
{% macro button(text, url) %}
  <a href="{{ url }}">{{ text }}</a>
{% endmacro %}
"#;

    pub(crate) const VCL_SAMPLE: &str = r#"vcl 4.1;

import std;

backend default {
    .host = "127.0.0.1";
    .port = "8080";
}

acl purge {
    "localhost";
}

sub vcl_recv {
    if (req.method == "PURGE") {
        if (!client.ip ~ purge) {
            return (synth(405, "Not allowed."));
        }
        return (purge);
    }
    unset req.http.Cookie;
}

sub vcl_backend_response {
    set beresp.ttl = 1h;
}
"#;

    #[test]
    fn every_language_has_its_grammar() {
        super::register();
        let registry = gpui_kit::component::highlighter::LanguageRegistry::singleton();
        let known = registry.languages();
        let missing: Vec<String> = crate::languages::Languages::builtin()
            .all()
            .iter()
            .map(|l| l.grammar().to_string())
            .filter(|g| !known.iter().any(|k| k.as_ref() == g.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "no grammar for {missing:?}; registered: {known:?}"
        );
    }
}

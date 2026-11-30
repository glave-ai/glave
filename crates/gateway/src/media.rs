//! A media tool's targets (`specs/gateway.md`, "Media tools"): each serves one quality tier,
//! with the settings the server gives its model there, and says what it can't do. A call goes
//! to its own tier's targets that can honour it (a transparent image only to a model that makes
//! one, an edit or references only to one that takes images in); when none of them can, to
//! those of the first other tier that can, never further; when none can, it is refused in one
//! sentence.

use glave_event::TokenCounts;
use glave_ports::{Failure, MediaAsk, ModelRequest, ProviderError, Purpose, Quality};
use serde_json::{Map, Value};

use crate::target::Target;

/// What a target serving a media tool does, as the server's settings say.
#[derive(Debug, Clone, PartialEq)]
pub struct Tier {
    /// The tier it serves.
    pub quality: Quality,
    /// What it is sent beside the call, as its service names it (`quality`, `resolution`).
    pub settings: Map<String, Value>,
    /// Whether its model makes a transparent background.
    pub transparent: bool,
    /// Whether its model takes images sent in with the call: an edit's image, references. The
    /// Gemini API's `images/generations` takes a prompt alone.
    pub takes_images: bool,
    /// The most tokens of images it gives out: what a call's worst case holds for them.
    pub output_tokens: u32,
    /// The tokens each image it makes counts, as its maker says, where its answer may count
    /// none (the Gemini API's): what such an answer is priced at for each image it made.
    pub image_tokens: Option<u32>,
    /// The shape it is asked for an edit that asks none, when its model keeps the image's own
    /// only so (GPT Image's `auto`); none leaves it out.
    pub edit_aspect_ratio: Option<String>,
}

/// What `images` made by `target` count, as its tier says each counts; none where it says
/// nothing, or nothing was made.
pub(crate) fn made_counts(target: &Target, images: usize) -> Option<TokenCounts> {
    let each = target.tier.as_deref()?.image_tokens?;
    let images = u64::try_from(images).ok().filter(|made| *made > 0)?;
    Some(TokenCounts {
        output: images.saturating_mul(u64::from(each)),
        ..TokenCounts::default()
    })
}

/// The targets of `route` a media call, `request` asking `ask`, may go to, in order: its tier's
/// that can honour it, else every other that can; refused when none can.
pub(crate) fn chosen(
    route: &[Target],
    request: &ModelRequest,
    ask: &MediaAsk,
) -> Result<Vec<Target>, ProviderError> {
    let purpose = request.purpose;
    let sends_images = purpose == Purpose::ImageEdit || !request.files.is_empty();
    let can = |target: &Target, does: fn(&Tier) -> bool| target.tier.as_deref().is_some_and(does);
    let takes_images = |target: &Target| can(target, |tier| tier.takes_images);
    let able = |target: &&Target| {
        (!ask.transparent || can(target, |tier| tier.transparent))
            && (!sends_images || takes_images(target))
    };
    let own = |target: &&Target| {
        target
            .tier
            .as_ref()
            .is_some_and(|tier| tier.quality == ask.quality)
    };
    let mine: Vec<Target> = route.iter().filter(own).filter(able).cloned().collect();
    if !mine.is_empty() {
        return Ok(mine);
    }
    // One tier on at most, so a failure that may pass never climbs to a dearer one still.
    let next = route
        .iter()
        .find(able)
        .and_then(|target| target.tier.as_ref());
    let next = next.map(|tier| tier.quality);
    let others: Vec<Target> = route
        .iter()
        .filter(able)
        .filter(|target| target.tier.as_ref().map(|tier| tier.quality) == next)
        .cloned()
        .collect();
    if !others.is_empty() {
        return Ok(others);
    }
    let reason = if route.is_empty() {
        format!("this server has no model for {}", purpose.id())
    } else if !sends_images || route.iter().any(takes_images) {
        "no model here makes an image with a transparent background: ask for one without".to_owned()
    } else {
        "no model here makes an image from images sent with it: ask for one from words alone"
            .to_owned()
    };
    Err(ProviderError::Unserved {
        failure: Failure::Rejected,
        reason,
    })
}

/// `ask` as `target` is sent it: with its tier's settings, and its shape for an edit that asks
/// none.
pub(crate) fn sent_to(ask: &MediaAsk, target: &Target, purpose: Purpose) -> MediaAsk {
    let Some(tier) = target.tier.as_deref() else {
        return ask.clone();
    };
    let aspect_ratio = match (&ask.aspect_ratio, purpose) {
        (None, Purpose::ImageEdit) => tier.edit_aspect_ratio.clone(),
        (asked, _) => asked.clone(),
    };
    MediaAsk {
        aspect_ratio,
        settings: tier.settings.clone(),
        ..ask.clone()
    }
}

#[cfg(test)]
mod tests;

use twilight_model::{
    http::interaction::{InteractionResponse, InteractionResponseType},
    id::{Id, marker::InteractionMarker},
};

use super::App;
use crate::{error::BotError, ui::Reply};

/// The only place that talks to Discord's interaction response endpoints.
pub(super) struct Responder<'a> {
    app: &'a App,
    interaction_id: Id<InteractionMarker>,
    token: &'a str,
}

impl<'a> Responder<'a> {
    pub(super) fn new(app: &'a App, interaction_id: Id<InteractionMarker>, token: &'a str) -> Self {
        Self {
            app,
            interaction_id,
            token,
        }
    }

    // why: always defer, since resolving a source easily exceeds Discord's 3 second deadline
    pub(super) async fn defer(&self) -> Result<(), BotError> {
        let response = InteractionResponse {
            kind: InteractionResponseType::DeferredChannelMessageWithSource,
            data: None,
        };
        self.client()
            .create_response(self.interaction_id, self.token, &response)
            .await?;
        Ok(())
    }

    pub(super) async fn edit(&self, reply: Reply) -> Result<(), BotError> {
        let embeds = [reply.into_embed()];
        self.client()
            .update_response(self.token)
            .embeds(Some(&embeds))
            .await?;
        Ok(())
    }

    fn client(&self) -> twilight_http::client::InteractionClient<'a> {
        self.app.http.interaction(self.app.application_id)
    }
}

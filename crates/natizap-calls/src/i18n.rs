//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    (
        "{caller} · group video call",
        "{caller} · chamada de vídeo em grupo",
    ),
    (
        "{caller} · group voice call",
        "{caller} · ligação de voz em grupo",
    ),
    // The bar, the stage and the floating panel.
    ("Open in its own window", "Abrir em janela"),
    ("Hang up", "Encerrar"),
    ("Calling…", "Chamando…"),
    ("Ringing…", "Chamando…"),
    ("Connecting…", "Conectando…"),
    ("Mute", "Desativar microfone"),
    ("Unmute", "Ativar microfone"),
    (
        "Show the call over the chat",
        "Mostrar a chamada sobre a conversa",
    ),
    ("Show only the bar", "Mostrar só a barra"),
    ("Share your screen", "Compartilhar tela"),
    ("Choosing what to share…", "Escolhendo o que compartilhar…"),
    ("Stop sharing your screen", "Parar de compartilhar a tela"),
    ("No camera found", "Nenhuma câmera encontrada"),
    ("Turn camera off", "Desligar câmera"),
    ("Turn camera on", "Ligar câmera"),
    ("Wants to turn on video", "Quer ligar o vídeo"),
    ("Turn on", "Ligar"),
    ("Not now", "Agora não"),
    ("Call ended", "Chamada encerrada"),
    ("Declined", "Recusada"),
    ("No answer", "Não atendida"),
    ("Call failed: {why}", "A chamada falhou: {why}"),
    ("Good connection", "Conexão boa"),
    ("Unsteady connection", "Conexão instável"),
    ("Poor connection", "Conexão ruim"),
    ("Leave full screen (Esc)", "Sair da tela cheia (Esc)"),
    ("Full screen", "Tela cheia"),
    ("Where the call shows", "Onde a chamada aparece"),
    ("Over the chat", "Sobre a conversa"),
    ("Fill the chat's area", "Ocupar a área da conversa"),
    ("Float as a small picture", "Flutuar em miniatura"),
    ("Only the bar", "Só a barra"),
    ("Show over the chat", "Mostrar sobre a conversa"),
    ("Camera off", "Câmera desligada"),
    ("Show everyone side by side", "Mostrar todos lado a lado"),
    ("Focus on them", "Destacar a outra pessoa"),
    ("You", "Você"),
    ("Your screen", "Sua tela"),
    ("Call", "Chamada"),
    // The call's small floating window.
    (
        "Speaker: {name} (click to change)",
        "Alto-falante: {name} (clique para trocar)",
    ),
    // The menu of how the other end is heard.
    ("Volume", "Volume"),
    ("Mute for me", "Silenciar para mim"),
    (
        "Only you hear the change: they are not told.",
        "Só você ouve a mudança: a pessoa não é avisada.",
    ),
    (
        "Their microphone is off",
        "O microfone da pessoa está desligado",
    ),
    ("Muted for you", "Silenciada para você"),
    // A call ringing.
    ("Decline", "Recusar"),
    ("Floating call box", "Caixa flutuante de chamada"),
    (
        "A call ringing shows as a box over the clock, with Answer and Decline, instead of a notification",
        "Uma chamada recebida aparece como uma caixa sobre o relógio, com Atender e Recusar, em vez de uma notificação",
    ),
    (
        "Block all incoming calls",
        "Bloquear todas as chamadas recebidas",
    ),
    (
        "Incoming calls are turned down at once, without ringing or showing; they still appear in the call history as missed. This wins over the recorded message below. Calls you make are not affected",
        "As chamadas recebidas são recusadas na hora, sem tocar nem aparecer; ainda aparecem no histórico como perdidas. As chamadas que você faz não são afetadas",
    ),
    ("Answer", "Atender"),
    ("Silence", "Silenciar"),
    ("Silenced", "Silenciado"),
    (
        "Silence the ringtone; the box stays",
        "Silenciar o toque; a caixa fica",
    ),
    (
        "Silenced — press to ring again",
        "Silenciado — pressione para tocar de novo",
    ),
    ("Incoming video call", "Chamada de vídeo recebida"),
    ("Incoming voice call", "Ligação de voz recebida"),
    (
        "Calling you · answering ends your call",
        "Chamando você · atender encerra sua chamada",
    ),
    // The shortcuts.
    ("Mute or unmute", "Desativar ou ativar microfone"),
    ("Turn the camera on or off", "Ligar ou desligar câmera"),
    // Sharing the screen.
    ("No screens to share", "Nenhuma tela para compartilhar"),
    ("No windows to share", "Nenhuma janela para compartilhar"),
    (
        "Looking for screens and windows…",
        "Procurando telas e janelas…",
    ),
    ("Screens", "Telas"),
    ("Windows", "Janelas"),
    ("Cancel", "Cancelar"),
    // The call history.
    ("Show less", "Mostrar menos"),
    ("Show each call", "Mostrar cada chamada"),
    ("Video call", "Chamada de vídeo"),
    ("Voice call", "Ligação de voz"),
    ("Calls", "Chamadas"),
    ("No calls yet.", "Nenhuma chamada ainda."),
    ("Missed", "Perdida"),
    ("Incoming", "Recebida"),
    ("Answered elsewhere", "Atendida em outro aparelho"),
    ("Not answered", "Não atendida"),
    ("Outgoing", "Efetuada"),
    ("Video", "Vídeo"),
    ("Voice", "Voz"),
    // The settings page.
    ("Kalimba", "Kalimba"),
    ("Guitar", "Violão"),
    ("Electric piano", "Piano elétrico"),
    ("System default", "Padrão do sistema"),
    ("Microphone", "Microfone"),
    ("Speaker", "Alto-falante"),
    ("Camera", "Câmera"),
    ("Ringtone", "Toque"),
    (
        "What a call coming in rings with. Choosing one plays it.",
        "O som de uma chamada recebida. Escolher um toque o reproduz.",
    ),
    ("Looking for devices…", "Procurando dispositivos…"),
    // Live captions.
    ("Turn captions on or off", "Ativar ou desativar as legendas"),
    ("Turn captions on", "Ativar legendas"),
    ("Turn captions off", "Desativar legendas"),
    (
        "Translate captions into your language",
        "Traduzir as legendas para o seu idioma",
    ),
    (
        "Show captions as said",
        "Mostrar as legendas como foram ditas",
    ),
    (
        "Captions could not start",
        "Não foi possível ativar as legendas",
    ),
    (
        "Downloading the speech model…",
        "Baixando o modelo de fala…",
    ),
    (
        "Downloading the translation models…",
        "Baixando os modelos de tradução…",
    ),
    (
        "Captions are not translated",
        "As legendas não estão sendo traduzidas",
    ),
    ("Listening…", "Ouvindo…"),
    (
        "Show captions on this computer?",
        "Mostrar legendas neste computador?",
    ),
    (
        "YAYAChats downloads a {size} MB speech model once. What the other end says is \
         then written down here: their voice never leaves your computer.",
        "O YAYAChats baixa uma vez um modelo de fala de {size} MB. O que a outra pessoa \
         diz passa a ser escrito aqui: a voz dela nunca sai do seu computador.",
    ),
    ("Download and show captions", "Baixar e mostrar legendas"),
    (
        "Translate captions on this computer?",
        "Traduzir as legendas neste computador?",
    ),
    (
        "YAYAChats downloads {size} MB of translation models once. Captions are then \
         translated here: they never leave your computer.",
        "O YAYAChats baixa uma vez {size} MB de modelos de tradução. As legendas passam a \
         ser traduzidas aqui: elas nunca saem do seu computador.",
    ),
    ("Download and translate", "Baixar e traduzir"),
    // Recording a call.
    ("Record this call", "Gravar esta chamada"),
    ("Stop recording", "Parar a gravação"),
    ("No sound", "Sem som"),
    ("Record this call?", "Gravar esta chamada?"),
    ("Record", "Gravar"),
    ("Cancel", "Cancelar"),
    (
        "Both sides are recorded to a WAV file on this computer, with a red dot \
         and a clock on screen while it goes. Recording someone may need their \
         consent where you or they are: ask first if you are not sure.",
        "Os dois lados são gravados em um arquivo WAV neste computador, com um ponto \
         vermelho e um relógio na tela enquanto grava. Gravar alguém pode exigir o \
         consentimento da pessoa onde você ou ela estiver: pergunte antes se não tiver certeza.",
    ),
    (
        "Send them a message saying so",
        "Enviar uma mensagem avisando",
    ),
    ("Don't show this again", "Não mostrar de novo"),
    (
        "This call is being recorded.",
        "Esta chamada está sendo gravada.",
    ),
    ("Call recording", "Gravação de chamadas"),
    (
        "Recording is off until you press Record in a call (or turn it on \
         below), and a red dot with a clock shows while it goes. Both sides \
         are mixed into a WAV file, about 2 MB a minute; your microphone is \
         recorded as heard here, even while muted. Recording someone may \
         need their consent where you or they are.",
        "A gravação fica desligada até você tocar em Gravar numa chamada (ou ligar \
         abaixo), e um ponto vermelho com um relógio aparece enquanto grava. Os dois \
         lados são misturados num arquivo WAV, cerca de 2 MB por minuto; seu microfone \
         é gravado como ouvido aqui, mesmo silenciado. Gravar alguém pode exigir o \
         consentimento da pessoa onde você ou ela estiver.",
    ),
    ("Record every call", "Gravar todas as chamadas"),
    (
        "Starts by itself once a call is under way",
        "Começa sozinha quando a chamada está em andamento",
    ),
    ("Tell the other end", "Avisar a outra pessoa"),
    (
        "Sends them a message: \u{201c}{text}\u{201d}",
        "Envia uma mensagem: \u{201c}{text}\u{201d}",
    ),
    ("Show the consent note", "Mostrar o aviso de consentimento"),
    (
        "Asked before a recording starts",
        "Perguntado antes de uma gravação começar",
    ),
    ("Recording folder", "Pasta das gravações"),
    (
        "Beside your downloads, in {folder}, a folder per contact and date",
        "Ao lado dos seus downloads, em {folder}, uma pasta por contato e data",
    ),
    ("Record into this folder", "Gravar nesta pasta"),
    ("Choose folder…", "Escolher pasta…"),
    ("Stop", "Parar"),
    ("Recordings", "Gravações"),
    ("Refresh", "Atualizar"),
    ("Open folder", "Abrir pasta"),
    ("Looking for recordings…", "Procurando gravações…"),
    ("No recordings yet.", "Nenhuma gravação ainda."),
    ("Show in folder", "Mostrar na pasta"),
    // Answering with a recorded message.
    ("Recorded message", "Mensagem gravada"),
    (
        "An incoming call is answered by itself, this message plays to the caller, then the call hangs up. Group calls are never answered this way, and your microphone is not heard.",
        "Uma chamada recebida é atendida sozinha, esta mensagem toca para quem ligou e depois a chamada encerra. Chamadas em grupo nunca são atendidas assim, e seu microfone não é ouvido.",
    ),
    (
        "Answer with a recorded message",
        "Atender com uma mensagem gravada",
    ),
    (
        "Plays the message below, then hangs up",
        "Toca a mensagem abaixo e depois encerra",
    ),
    ("Message file", "Arquivo da mensagem"),
    (
        "On, but no message chosen yet: calls ring as usual",
        "Ligado, mas nenhuma mensagem escolhida ainda: as chamadas tocam como sempre",
    ),
    ("No message chosen yet", "Nenhuma mensagem escolhida ainda"),
    ("Remove", "Remover"),
    ("Choose file…", "Escolher arquivo…"),
    ("Record message", "Gravar mensagem"),
    ("Stop recording", "Parar de gravar"),
    (
        "Play this message to callers",
        "Tocar esta mensagem para quem ligar",
    ),
    ("Keeping the message…", "Guardando a mensagem…"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

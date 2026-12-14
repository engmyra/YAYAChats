//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    // The privacy blur's cover.
    ("Blurred", "Desfocado"),
    (
        "Hover or click to show",
        "Passe o mouse ou clique para mostrar",
    ),
    // What the user missed, summed up.
    ("Sum up what I missed", "Resumir o que perdi"),
    ("Sum up", "Resumir"),
    ("What you missed", "O que você perdeu"),
    (
        "Nobody else wrote since your last message.",
        "Ninguém mais escreveu desde a sua última mensagem.",
    ),
    ("Talked about: {topics}", "Assuntos: {topics}"),
    ("For you", "Para você"),
    ("Highlights", "Destaques"),
    ("Shared", "Compartilhado"),
    ("{count} links", "{count} links"),
    // A picture downloading.
    ("{received} of {size}", "{received} de {size}"),
    ("{count} photos and videos", "{count} fotos e vídeos"),
    ("{count} documents", "{count} documentos"),
    ("1 message", "1 mensagem"),
    ("{count} messages", "{count} mensagens"),
    (
        "{count} messages from {people} people",
        "{count} mensagens de {people} pessoas",
    ),
    ("{line} · since {time}", "{line} · desde {time}"),
    ("{named} and 1 other", "{named} e mais 1"),
    ("{named} and {others} others", "{named} e mais {others}"),
    ("Most active: {people}", "Mais ativos: {people}"),
    // Shared places.
    ("Live location", "Localização em tempo real"),
    // Days, dates and times.
    ("Today", "Hoje"),
    ("Yesterday", "Ontem"),
    ("{day} {month}", "{day} de {month}"),
    ("{day} {month} {year}", "{day} de {month} de {year}"),
    ("{month} {year}", "{month} de {year}"),
    ("Earlier", "Antes"),
    ("In 1 hour", "Em 1 hora"),
    ("Tonight at 20:00", "Hoje às 20:00"),
    ("Tomorrow at 09:00", "Amanhã às 09:00"),
    // The header.
    ("Group", "Grupo"),
    ("typing…", "digitando…"),
    ("recording audio…", "gravando áudio…"),
    ("online", "online"),
    (
        "last seen today at {time}",
        "visto por último hoje às {time}",
    ),
    (
        "last seen yesterday at {time}",
        "visto por último ontem às {time}",
    ),
    (
        "last seen {date} at {time}",
        "visto por último em {date} às {time}",
    ),
    ("Search (Ctrl+F)", "Pesquisar (Ctrl+F)"),
    ("Menu", "Menu"),
    ("Notes & tags", "Notas e tags"),
    ("Video call", "Chamada de vídeo"),
    ("Voice call", "Ligação de voz"),
    ("Group info", "Dados do grupo"),
    ("Contact info", "Dados do contato"),
    ("Mute notifications", "Silenciar notificações"),
    ("Unmute notifications", "Reativar notificações"),
    ("Close chat", "Fechar conversa"),
    ("{first} and {second}", "{first} e {second}"),
    ("{first} and {count} others", "{first} e mais {count}"),
    // Bubbles.
    ("You", "Você"),
    ("Someone", "Alguém"),
    ("Message", "Mensagem"),
    ("edited", "editada"),
    ("This message was deleted", "Esta mensagem foi apagada"),
    ("Export chat", "Exportar conversa"),
    ("Export here", "Exportar aqui"),
    (
        "This chat is locked on this computer, so it cannot be exported. Unlock it first.",
        "Esta conversa está trancada neste computador, então não pode ser exportada. Destrance-a primeiro.",
    ),
    ("OK", "OK"),
    ("Format", "Formato"),
    ("Text", "Texto"),
    ("Page", "Página"),
    ("Both", "Ambos"),
    ("ZIP with attachments", "ZIP com anexos"),
    ("Include attachments", "Incluir anexos"),
    ("All messages", "Todas as mensagens"),
    ("Last 30 days", "Últimos 30 dias"),
    ("Custom range", "Período personalizado"),
    ("From", "De"),
    ("To", "Até"),
    (
        "Only what YAYAChats has here is exported: history that never synced to this computer and attachments not downloaded yet are left out.",
        "Só o que o YAYAChats tem aqui é exportado: histórico que nunca sincronizou neste computador e anexos ainda não baixados ficam de fora.",
    ),
    ("Export…", "Exportar…"),
    ("Scheduled and reminders", "Agendadas e lembretes"),
    (
        "Nothing waiting. Send a message later from a chat, or set a reminder on a message.",
        "Nada aguardando. Envie uma mensagem depois a partir de uma conversa, ou defina um lembrete em uma mensagem.",
    ),
    ("Edit scheduled message", "Editar mensagem agendada"),
    ("Edit reminder", "Editar lembrete"),
    ("Save", "Salvar"),
    ("Repeat", "Repetir"),
    ("Once", "Uma vez"),
    ("Daily", "Diariamente"),
    ("Weekly", "Semanalmente"),
    ("Monthly", "Mensalmente"),
    ("Tomorrow {time}", "Amanhã {time}"),
    ("file attached", "arquivo anexado"),
    ("Not sent", "Não enviada"),
    ("Forwarded", "Encaminhada"),
    ("Forwarded many times", "Encaminhada com frequência"),
    ("Community admin", "Admin da comunidade"),
    ("React", "Reagir"),
    ("Remove reaction", "Remover reação"),
    ("Reply", "Responder"),
    ("Replies", "Respostas"),
    ("1 reply", "1 resposta"),
    ("{count} replies", "{count} respostas"),
    ("View replies", "Ver respostas"),
    ("Reply in thread", "Responder no tópico"),
    ("More reactions", "Mais reações"),
    ("1 page", "1 página"),
    ("{count} pages", "{count} páginas"),
    ("Answered", "Atendida"),
    ("Outgoing", "Efetuada"),
    ("Answered on another device", "Atendida em outro aparelho"),
    ("Missed", "Perdida"),
    ("No answer", "Não atendida"),
    ("Declined", "Recusada"),
    ("Vote from your phone", "Vote pelo celular"),
    ("Select one or more", "Selecione uma ou mais"),
    ("Select one", "Selecione uma"),
    ("1 vote", "1 voto"),
    ("{count} votes", "{count} votos"),
    ("View votes", "Ver votos"),
    ("Transcribe", "Transcrever"),
    ("Transcribing…", "Transcrevendo…"),
    (
        "Downloading the speech model…",
        "Baixando o modelo de fala…",
    ),
    (
        "Could not transcribe this note",
        "Não foi possível transcrever este áudio",
    ),
    ("Translate", "Traduzir"),
    ("Show original", "Ver original"),
    ("Translate on this computer?", "Traduzir neste computador?"),
    (
        "YAYAChats downloads {size} MB of translation models once. Messages are \
         then translated here: they never leave your computer.",
        "O YAYAChats baixa {size} MB de modelos de tradução uma vez. As mensagens \
         passam a ser traduzidas aqui: elas nunca saem do seu computador.",
    ),
    (
        "Downloading the translation models…",
        "Baixando os modelos de tradução…",
    ),
    ("Translating…", "Traduzindo…"),
    ("Already in your language", "Já está no seu idioma"),
    (
        "Could not translate: the free online service is rate-limiting — try again later",
        "Não foi possível traduzir: o serviço online gratuito está limitando o uso — tente de novo mais tarde",
    ),
    (
        "Could not translate: the free online service refused — try again later",
        "Não foi possível traduzir: o serviço online gratuito recusou — tente de novo mais tarde",
    ),
    (
        "Could not translate online: {reason}",
        "Não foi possível traduzir online: {reason}",
    ),
    (
        "Could not translate on this computer: {reason}",
        "Não foi possível traduzir neste computador: {reason}",
    ),
    (
        "Not translated: online translation needs your OK first — use Translate on this message",
        "Não traduzido: a tradução online precisa da sua autorização primeiro — use Traduzir nesta mensagem",
    ),
    (
        "Not translated: the local translation models are not downloaded — use Translate on this message",
        "Não traduzido: os modelos de tradução locais não foram baixados — use Traduzir nesta mensagem",
    ),
    ("Translated", "Traduzido"),
    ("Translated from {language}", "Traduzido do {language}"),
    ("Copy translation", "Copiar tradução"),
    (
        "Auto-translate this chat",
        "Traduzir esta conversa automaticamente",
    ),
    ("Stop auto-translating", "Parar de traduzir automaticamente"),
    ("Hide smart replies here", "Ocultar respostas rápidas aqui"),
    ("Show smart replies here", "Mostrar respostas rápidas aqui"),
    ("Translation", "Tradução"),
    ("Translate into", "Traduzir para"),
    ("Online translation", "Tradução online"),
    (
        "Free Google service, no key and no 308 MB download, much better \
         Arabic. Message text is sent to Google; off, messages translate \
         only on this computer, after a model download.",
        "Serviço gratuito do Google, sem chave e sem baixar 308 MB, árabe \
         muito melhor. O texto das mensagens é enviado ao Google; desligado, \
         as mensagens são traduzidas só neste computador, após baixar o modelo.",
    ),
    (
        "Auto-translate a chat from its menu. Results are kept, so each \
         message is translated once.",
        "Traduza uma conversa automaticamente pelo menu dela. Os resultados \
         ficam guardados, então cada mensagem é traduzida uma vez.",
    ),
    ("Translate online?", "Traduzir online?"),
    (
        "YAYAChats sends this message's text to Google's free translation \
         service — no key, no 308 MB model download, and much better Arabic. \
         The text leaves your computer, and the free service may rate-limit. \
         Results are kept here, so each message is sent once. Turn online \
         translation off in Settings to translate only on this computer.",
        "O YAYAChats envia o texto desta mensagem ao serviço gratuito de \
         tradução do Google — sem chave, sem baixar 308 MB de modelo e com \
         árabe muito melhor. O texto sai do seu computador e o serviço gratuito \
         pode limitar o uso. Os resultados ficam guardados aqui, então cada \
         mensagem é enviada uma vez. Desligue a tradução online nas \
         Configurações para traduzir só neste computador.",
    ),
    ("Auto (Arabic / English)", "Automático (árabe / inglês)"),
    ("Interface language", "Idioma da interface"),
    ("Smart replies", "Respostas rápidas"),
    ("Reply suggestions", "Sugestões de resposta"),
    (
        "Three chips over the composer; a tap only fills it in",
        "Três sugestões sobre o campo de mensagem; um toque só a preenche",
    ),
    (
        "When an incoming message holds the word, its reply is offered first.",
        "Quando uma mensagem recebida contém a palavra, sua resposta é oferecida primeiro.",
    ),
    (
        "Transcribe voice notes on this computer?",
        "Transcrever mensagens de voz neste computador?",
    ),
    (
        "YAYAChats downloads a {size} MB speech model once. Voice notes are then turned into \
         text here: their sound never leaves your computer.",
        "O YAYAChats baixa uma vez um modelo de fala de {size} MB. Depois, as mensagens de voz \
         viram texto aqui: o som delas nunca sai do seu computador.",
    ),
    ("Download and transcribe", "Baixar e transcrever"),
    ("1 unread message", "1 mensagem não lida"),
    ("{count} unread messages", "{count} mensagens não lidas"),
    ("Latest messages", "Mensagens mais recentes"),
    (
        "Load earlier messages from your phone",
        "Carregar mensagens antigas do celular",
    ),
    ("Asking your phone…", "Pedindo ao celular…"),
    // The message's menu and its dialogs.
    ("Send again", "Enviar de novo"),
    ("Edit", "Editar"),
    ("Copy selection", "Copiar seleção"),
    ("Copy", "Copiar"),
    ("Copied", "Copiado"),
    ("Copy diagnostics", "Copiar diagnósticos"),
    // The composer's right-click menu.
    ("Cut", "Recortar"),
    ("Paste", "Colar"),
    ("Paste as plain text", "Colar como texto simples"),
    ("Paste image", "Colar imagem"),
    ("Insert image…", "Inserir imagem…"),
    ("Bold", "Negrito"),
    ("Italic", "Itálico"),
    ("Strikethrough", "Tachado"),
    ("Monospace", "Monoespaçado"),
    ("Emoji…", "Emoji…"),
    ("Info", "Dados"),
    ("Delete", "Apagar"),
    ("Select", "Selecionar"),
    ("Copy image", "Copiar imagem"),
    // Scanning the words in a photo, in the viewer.
    ("Scan text", "Ler texto"),
    ("Scan text in this photo", "Ler o texto desta foto"),
    (
        "Reading text on this computer needs a {size} MB download, once. The photo stays here.",
        "Ler texto neste computador precisa baixar {size} MB, uma vez. A foto fica aqui.",
    ),
    ("Download and scan", "Baixar e ler"),
    (
        "Downloading the reading models…",
        "Baixando os modelos de leitura…",
    ),
    (
        "No text found in this photo.",
        "Nenhum texto encontrado nesta foto.",
    ),
    ("Scan again", "Ler de novo"),
    (
        "This photo is not downloaded yet. Wait for it, then scan again.",
        "Esta foto ainda não foi baixada. Espere e leia de novo.",
    ),
    (
        "The text in this photo could not be read.",
        "Não foi possível ler o texto desta foto.",
    ),
    (
        "Select part of it, or copy it all.",
        "Selecione uma parte, ou copie tudo.",
    ),
    ("Copy all", "Copiar tudo"),
    ("Save as…", "Salvar como…"),
    ("Download", "Baixar"),
    ("Download selected", "Baixar selecionados"),
    ("Save selected to…", "Salvar selecionados em…"),
    ("Copy links", "Copiar links"),
    ("selected", "selecionados"),
    ("Clear", "Limpar"),
    ("Deselect", "Desmarcar"),
    (
        "Download all ({count} remaining) to download folder",
        "Baixar tudo ({count} restantes) para a pasta de downloads",
    ),
    (
        "Save all ({count} downloaded) to…",
        "Salvar tudo ({count} baixados) em…",
    ),
    ("Save copies here", "Salvar cópias aqui"),
    (
        "Save as… to a folder you pick",
        "Salvar como… numa pasta que você escolher",
    ),
    ("Show in folder", "Mostrar na pasta"),
    ("Zoom in", "Ampliar"),
    ("Zoom out", "Reduzir"),
    ("Reset zoom", "Redefinir zoom"),
    ("Open with system player", "Abrir no player do sistema"),
    ("Open in other app", "Abrir em outro aplicativo"),
    ("Open file", "Abrir arquivo"),
    ("Forward", "Encaminhar"),
    ("Pin", "Fixar"),
    ("Unpin", "Desafixar"),
    ("Star", "Favoritar"),
    ("Remind me", "Lembrar-me"),
    ("Cancel reminder ({when})", "Cancelar lembrete ({when})"),
    ("Remind me of this message", "Lembrar desta mensagem"),
    ("Custom…", "Personalizado…"),
    ("Send later", "Enviar depois"),
    ("Send then", "Enviar então"),
    (
        "Pick a day and time on the calendar.",
        "Escolha um dia e horário no calendário.",
    ),
    (
        "Pick a day and time, or write one like 2026-12-31 09:00, then pick Custom.",
        "Ou escreva uma data e hora, como 2026-12-31 09:00, e escolha Personalizado.",
    ),
    (
        "That is not a future date and time. Pick one on the calendar, or write it like 2026-12-31 09:00.",
        "Isso não é uma data e hora futura. Escreva como 2026-12-31 09:00.",
    ),
    (
        "YAYAChats tells you, even with the window closed.",
        "O YAYAChats avisa, mesmo com a janela fechada.",
    ),
    ("Unstar", "Desfavoritar"),
    ("Add to favorites", "Adicionar às favoritas"),
    ("Remove from favorites", "Remover das favoritas"),
    ("Delete message?", "Apagar mensagem?"),
    ("Delete {count} messages?", "Apagar {count} mensagens?"),
    (
        "Delete it for everyone in this chat, or only from your devices.",
        "Apague para todos nesta conversa, ou só dos seus aparelhos.",
    ),
    (
        "It is deleted from your devices; others still see it.",
        "Ela é apagada dos seus aparelhos; os outros ainda a veem.",
    ),
    (
        "Delete them for everyone in this chat, or only from your devices.",
        "Apague para todos nesta conversa, ou só dos seus aparelhos.",
    ),
    (
        "They are deleted from your devices; others still see them.",
        "Elas são apagadas dos seus aparelhos; os outros ainda as veem.",
    ),
    ("Cancel", "Cancelar"),
    ("Delete for me", "Apagar para mim"),
    ("Delete for everyone", "Apagar para todos"),
    (
        "Choose how long your pin lasts",
        "Escolha por quanto tempo fixar",
    ),
    (
        "You can unpin at any time.",
        "Você pode desafixar a qualquer momento.",
    ),
    ("Select all", "Selecionar tudo"),
    ("Select none", "Selecionar nenhuma"),
    ("Select messages", "Selecionar mensagens"),
    ("Export selected", "Exportar selecionadas"),
    (
        "The selected messages only. Attachments not downloaded yet and \
         messages that open only once are left out.",
        "Só as mensagens selecionadas. Anexos ainda não baixados e \
         mensagens de visualização única ficam de fora.",
    ),
    (
        "Yours can be deleted for everyone; the rest are deleted only from your devices.",
        "As suas podem ser apagadas para todos; as outras, só dos seus aparelhos.",
    ),
    ("1 selected", "1 selecionada"),
    ("{count} selected", "{count} selecionadas"),
    ("Message info", "Dados da mensagem"),
    (
        "Nothing yet: who gets and reads it shows here as they do.",
        "Nada ainda: quem receber e ler aparece aqui assim que isso acontecer.",
    ),
    ("Read", "Lida"),
    ("Delivered", "Entregue"),
    ("No one yet", "Ninguém ainda"),
    // The composer.
    ("Send", "Enviar"),
    ("Attach", "Anexar"),
    ("Emoji", "Emoji"),
    ("Emoji and stickers", "Emoji e figurinhas"),
    ("Stickers", "Figurinhas"),
    ("Play sticker sound", "Ouvir som da figurinha"),
    ("Pause sticker sound", "Pausar som da figurinha"),
    // GIFs.
    ("GIFs", "GIFs"),
    ("Search GIFs", "Pesquisar GIFs"),
    (
        "No GIFs yet. The GIFs sent and received in your chats show here.",
        "Nenhum GIF ainda. Os GIFs enviados e recebidos nas suas conversas aparecem aqui.",
    ),
    ("No GIFs match.", "Nenhum GIF encontrado."),
    ("Add to GIF favorites", "Adicionar aos GIFs favoritos"),
    ("Remove from GIF favorites", "Remover dos GIFs favoritos"),
    ("Document", "Documento"),
    ("Photos & videos", "Fotos e vídeos"),
    ("Audio", "Áudio"),
    ("Contact", "Contato"),
    ("Poll", "Enquete"),
    (
        "Only admins can send messages",
        "Só admins podem enviar mensagens",
    ),
    (
        "Only community admins can send messages",
        "Só admins da comunidade podem enviar mensagens",
    ),
    ("Editing message", "Editando mensagem"),
    ("Sending", "Enviando"),
    ("Undo", "Desfazer"),
    ("Record a voice message", "Gravar mensagem de voz"),
    ("Record a video message", "Gravar mensagem de vídeo"),
    ("Recording a video message", "Gravando mensagem de vídeo"),
    ("Opening the camera…", "Abrindo a câmera…"),
    (
        "The camera could not be opened. Check that YAYAChats may use it in your system's \
         privacy settings.",
        "Não foi possível abrir a câmera. Confira se o YAYAChats pode usá-la nas \
         configurações de privacidade do sistema.",
    ),
    (
        "The video message could not be recorded.",
        "Não foi possível gravar a mensagem de vídeo.",
    ),
    ("Discard", "Descartar"),
    (
        "No microphone was found.",
        "Nenhum microfone foi encontrado.",
    ),
    (
        "The microphone could not be opened. Check that YAYAChats may use it in your system's \
         privacy settings.",
        "Não foi possível abrir o microfone. Confira se o YAYAChats pode usá-lo nas \
         configurações de privacidade do sistema.",
    ),
    (
        "Drop files to attach them",
        "Solte os arquivos para anexá-los",
    ),
    (
        "Photos, videos and documents, up to {count} at once",
        "Fotos, vídeos e documentos, até {count} de uma vez",
    ),
    ("Add a caption", "Adicionar legenda"),
    ("Add", "Adicionar"),
    ("Send {count} files", "Enviar {count} arquivos"),
    // Photo drafts: files staged and kept automatically for later.
    (
        "Throw these files and their draft away",
        "Descartar estes arquivos e o rascunho deles",
    ),
    ("Photo draft", "Rascunho de foto"),
    ("Delete draft", "Apagar rascunho"),
    ("Video", "Vídeo"),
    ("File", "Arquivo"),
    ("Add to calendar", "Adicionar à agenda"),
    ("Dismiss", "Dispensar"),
    ("Clear failed", "Limpar falhas"),
    ("Ask a question", "Faça uma pergunta"),
    ("Add option", "Adicionar opção"),
    ("Create poll", "Criar enquete"),
    ("Question", "Pergunta"),
    ("Options", "Opções"),
    ("Allow multiple answers", "Permitir várias respostas"),
    // The emoji picker.
    ("Frequently used", "Usados com frequência"),
    ("Smileys & emotion", "Carinhas e emoções"),
    ("People & body", "Pessoas e corpo"),
    ("Animals & nature", "Animais e natureza"),
    ("Food & drink", "Comidas e bebidas"),
    ("Travel & places", "Viagens e lugares"),
    ("Activities", "Atividades"),
    ("Objects", "Objetos"),
    ("Symbols", "Símbolos"),
    ("Flags", "Bandeiras"),
    // Searching.
    ("Search", "Pesquisar"),
    ("Search in this chat", "Pesquisar nesta conversa"),
    // Filtering a chat by who wrote.
    ("Filter by contact", "Filtrar por contato"),
    ("Contacts", "Contatos"),
    ("Search contacts", "Pesquisar contatos"),
    ("All contacts", "Todos os contatos"),
    (
        "Show only these people's messages",
        "Mostrar só as mensagens destas pessoas",
    ),
    ("Nobody matches", "Ninguém corresponde"),
    ("Searching…", "Pesquisando…"),
    ("No results", "Nenhum resultado"),
    ("{at} of {total}", "{at} de {total}"),
    ("{total} found", "{total} encontradas"),
    ("Older (Enter)", "Anterior (Enter)"),
    ("Newer (Shift+Enter)", "Próxima (Shift+Enter)"),
    ("Close (Esc)", "Fechar (Esc)"),
    ("Messages", "Mensagens"),
    ("No messages", "Nenhuma mensagem"),
    ("Newest {count}", "As {count} mais recentes"),
    ("Match case", "Diferenciar maiúsculas"),
    ("All", "Tudo"),
    ("Photos", "Fotos"),
    ("Documents", "Documentos"),
    ("Links", "Links"),
    // Photos and videos, and the chat's media, links and docs.
    ("Previous (←)", "Anterior (←)"),
    ("Next (→)", "Próxima (→)"),
    ("Go to message", "Ir para a mensagem"),
    ("Loading…", "Carregando…"),
    (
        "WhatsApp refused this file. Ask the sender to send it again.",
        "O WhatsApp recusou este arquivo. Peça para quem enviou mandar de novo.",
    ),
    (
        "This file could not be downloaded.",
        "Não foi possível baixar este arquivo.",
    ),
    ("Media, links and docs", "Mídia, links e docs"),
    ("Close", "Fechar"),
    ("Maximize", "Maximizar"),
    ("Restore", "Restaurar"),
    ("Media", "Mídia"),
    ("Docs", "Docs"),
    ("Starred", "Favoritas"),
    ("Starred messages", "Mensagens favoritas"),
    ("Reading the chat…", "Lendo a conversa…"),
    ("Nothing matches the search", "Nada corresponde à pesquisa"),
    ("No photos or videos yet", "Nenhuma foto ou vídeo ainda"),
    ("No documents yet", "Nenhum documento ainda"),
    ("No links yet", "Nenhum link ainda"),
    ("No starred messages", "Nenhuma mensagem favorita"),
    ("Not downloaded", "Não baixado"),
    ("Contacts", "Contatos"),
    ("Search contacts", "Pesquisar contatos"),
    ("Images", "Imagens"),
    ("Clear filters", "Limpar filtros"),
    (
        "Nothing matches the filters",
        "Nada corresponde aos filtros",
    ),
    ("No contacts match", "Nenhum contato corresponde"),
    ("Open", "Abrir"),
    ("Open link", "Abrir link"),
    ("Copy link", "Copiar link"),
    // Settings.
    ("Typing", "Digitação"),
    ("Names while typing", "Nomes ao digitar"),
    (
        "Say who is typing beside their pictures",
        "Mostrar quem está digitando ao lado da foto",
    ),
    ("Undo send", "Desfazer envio"),
    // The Downloads page.
    ("Active", "Ativos"),
    ("Queued", "Na fila"),
    ("Paused", "Pausados"),
    ("Failed", "Falharam"),
    ("Pause", "Pausar"),
    ("Resume", "Retomar"),
    ("Retry", "Tentar de novo"),
    ("Pause all", "Pausar todos"),
    ("Resume all", "Retomar todos"),
    ("Asked for", "Pedido"),
    ("Automatic", "Automático"),
    ("Nothing is downloading.", "Nada está baixando."),
    (
        "Pausing stops a download; resuming starts the file again from the beginning.",
        "Pausar para um download; retomar começa o arquivo de novo, do início.",
    ),
    ("Automatic download", "Download automático"),
    (
        "What is off downloads when you click it.",
        "O que estiver desligado baixa quando você clicar.",
    ),
    ("Photos in chats", "Fotos nas conversas"),
    ("Stickers in chats", "Figurinhas nas conversas"),
    (
        "Download files automatically",
        "Baixar arquivos automaticamente",
    ),
    (
        "In this account; a chat set to Always still downloads",
        "Nesta conta; uma conversa em Sempre continua baixando",
    ),
    ("Videos", "Vídeos"),
    ("Documents", "Documentos"),
    ("Documents and other files", "Documentos e outros arquivos"),
    (
        "Voice notes and audio files",
        "Recados de voz e arquivos de áudio",
    ),
    ("Auto-download age", "Idade do download automático"),
    (
        "Anything older than this waits until you open it, so scrolling back does not pull old files",
        "O que for mais antigo espera você abrir, para rolar para trás não baixar arquivos antigos",
    ),
    ("New messages only", "Só mensagens novas"),
    ("Last day", "Último dia"),
    ("Last week", "Última semana"),
    ("Last month", "Último mês"),
    ("No limit", "Sem limite"),
    (
        "No automatic downloads in archived chats",
        "Sem downloads automáticos em conversas arquivadas",
    ),
    (
        "In every account; a chat set to Always still downloads",
        "Em todas as contas; uma conversa em Sempre continua baixando",
    ),
    ("Download folder", "Pasta de downloads"),
    (
        "{folder} — then a folder for your account name or number, one for each chat, one for the message's date, with Download and Sent inside",
        "{folder} — depois uma pasta para o nome ou número da sua conta, uma para cada conversa, uma para a data da mensagem, com Download e Sent dentro",
    ),
    (
        "{folder} (default) — then a folder for your account name or number, one for each chat, one for the message's date, with Download and Sent inside. Choose a folder to use it instead",
        "{folder} (padrão) — depois uma pasta para o nome ou número da sua conta, uma para cada conversa, uma para a data da mensagem, com Download e Sent dentro. Escolha uma pasta para usá-la",
    ),
    ("Use default", "Usar o padrão"),
    (
        "Downloads go to YAYAChats's own folder. Choose one to keep them by chat and date, in Download and Sent folders, instead",
        "Os downloads vão para a pasta do YAYAChats. Escolha uma para guardá-los por conversa e data, em pastas Download e Sent",
    ),
    ("Choose folder…", "Escolher pasta…"),
    ("Download into this folder", "Baixar para esta pasta"),
    (
        "GIFs, video notes and videos",
        "GIFs, recados de vídeo e vídeos",
    ),
    ("Check spelling", "Verificar ortografia"),
    (
        "Underline misspelled words, in Portuguese and English",
        "Sublinhar palavras com erro, em português e inglês",
    ),
    ("Finding corrections…", "Procurando correções…"),
    ("No corrections", "Nenhuma correção"),
    ("Add to dictionary", "Adicionar ao dicionário"),
    ("Find photos by their text", "Encontrar fotos pelo texto"),
    ("Found in the photo's text", "Encontrado no texto da foto"),
    (
        "Read the words in photos on this computer, after a {size} MB download",
        "Ler as palavras das fotos neste computador, após baixar {size} MB",
    ),
    (
        "Downloading the reading models…",
        "Baixando os modelos de leitura…",
    ),
    ("{count} photos left to read", "Faltam ler {count} fotos"),
    (
        "Every downloaded photo is read",
        "Todas as fotos baixadas foram lidas",
    ),
    (
        "The reading models could not be downloaded",
        "Não foi possível baixar os modelos de leitura",
    ),
    ("Dictate", "Ditar"),
    ("Stop dictating", "Parar de ditar"),
    (
        "Writing down the last words…",
        "Escrevendo as últimas palavras…",
    ),
    (
        "Listening… click the waveform again to stop",
        "Ouvindo… clique na onda de novo para parar",
    ),
    (
        "Downloading the speech model… keep talking, nothing is lost",
        "Baixando o modelo de fala… pode continuar falando, nada se perde",
    ),
    ("Dictate on this computer?", "Ditar neste computador?"),
    (
        "YAYAChats downloads a {size} MB speech model once. What you say is then \
         written down here: your voice never leaves your computer.",
        "O YAYAChats baixa uma vez um modelo de fala de {size} MB. O que você diz \
         passa a ser escrito aqui: sua voz nunca sai do seu computador.",
    ),
    (
        "Wait 5 seconds before a message goes, to take it back",
        "Esperar 5 segundos antes de enviar, para poder desfazer",
    ),
    ("Voice notes", "Mensagens de voz"),
    ("Language", "Idioma"),
    ("Auto", "Automático"),
    (
        "Auto can miss on short notes",
        "O automático pode errar em áudios curtos",
    ),
    ("Quick replies", "Respostas rápidas"),
    (
        "Type / and the word in a chat to send its text.",
        "Digite / e a palavra numa conversa para enviar o texto dela.",
    ),
    ("word", "palavra"),
    ("What it sends", "O que ela envia"),
    ("Background", "Fundo"),
    ("Dotted background", "Fundo pontilhado"),
    (
        "A faint grid of dots behind the messages",
        "Uma grade suave de pontos atrás das mensagens",
    ),
    // The Storage page.
    ("{size} in {count} files", "{size} em {count} arquivos"),
    ("{size} · {count} files", "{size} · {count} arquivos"),
    ("Scanning…", "Analisando…"),
    ("Scan again", "Analisar de novo"),
    (
        "{count} files deleted, {size} freed.",
        "{count} arquivos apagados, {size} liberados.",
    ),
    (
        "Locked chats and messages that open only once count in the total, but are left out of the lists and cleanups below.",
        "Conversas trancadas e mensagens de visualização única contam no total, mas ficam fora das listas e limpezas abaixo.",
    ),
    ("By type", "Por tipo"),
    ("By chat", "Por conversa"),
    ("Voice", "Áudios"),
    ("Other", "Outros"),
    ("Locked chats", "Conversas trancadas"),
    ("Other files", "Outros arquivos"),
    ("Clean up…", "Limpar…"),
    ("Largest files", "Maiores arquivos"),
    ("No downloaded files yet.", "Nenhum arquivo baixado ainda."),
    ("Duplicates", "Duplicados"),
    ("Find duplicates", "Procurar duplicados"),
    ("Looking for duplicates…", "Procurando duplicados…"),
    ("No duplicates found.", "Nenhum duplicado encontrado."),
    (
        "Too many same-size files to check them all; the largest were checked first.",
        "Arquivos demais com o mesmo tamanho para conferir todos; os maiores foram conferidos primeiro.",
    ),
    (
        "Delete selected copies ({size})",
        "Apagar cópias selecionadas ({size})",
    ),
    (
        "{count} copies selected · {size}",
        "{count} cópias selecionadas · {size}",
    ),
    ("Keep: {path}", "Manter: {path}"),
    ("Clean up old media", "Limpar mídia antiga"),
    ("Older than {days} days", "Mais de {days} dias"),
    (
        "Older than {days} days ({count} files)",
        "Mais de {days} dias ({count} arquivos)",
    ),
    ("All chats", "Todas as conversas"),
    (
        "{count} files, {size}, would be deleted. Their messages stay and can be downloaded again.",
        "{count} arquivos, {size}, seriam apagados. As mensagens ficam e podem ser baixadas de novo.",
    ),
    ("Delete {count} files…", "Apagar {count} arquivos…"),
    ("Nothing to delete…", "Nada para apagar…"),
    ("Deleting…", "Apagando…"),
    ("Nothing to clean up", "Nada para limpar"),
    (
        "No downloaded files this old are kept here, so nothing \
         would be deleted. Pick a shorter time under Clean up \
         old media to take newer files.",
        "Nenhum arquivo baixado tão antigo está guardado aqui, então nada \
         seria apagado. Escolha um tempo menor em Limpar mídia antiga \
         para apagar arquivos mais novos.",
    ),
    ("Delete {name} ({size})?", "Apagar {name} ({size})?"),
    (
        "Delete {count} duplicate copies ({size})?",
        "Apagar {count} cópias duplicadas ({size})?",
    ),
    (
        "{groups} duplicate groups · {count} extra copies · \
         {size} can be freed. The first path in each group is kept; \
         tick the extra copies to delete.",
        "{groups} grupos duplicados · {count} cópias extras · \
         {size} podem ser liberados. O primeiro caminho de cada grupo é mantido; \
         marque as cópias extras para apagar.",
    ),
    (
        "{groups} duplicate groups. One copy of each is kept, \
         in its Download or Sent folder when there is one. \
         These copies go:",
        "{groups} grupos duplicados. Uma cópia de cada um é mantida, \
         na pasta Download ou Sent quando houver uma. \
         Estas cópias serão apagadas:",
    ),
    ("and {count} more", "e mais {count}"),
    (
        "Delete {count} files ({size})?",
        "Apagar {count} arquivos ({size})?",
    ),
    (
        "The files are deleted from this computer. Their messages stay \
         and the attachments can be downloaded again, but they do not \
         download again on their own.",
        "Os arquivos são apagados deste computador. As mensagens ficam \
         e os anexos podem ser baixados de novo, mas não baixam de novo \
         sozinhos.",
    ),
    (
        "The files are gone from this computer.",
        "Os arquivos saíram deste computador.",
    ),
    (
        "{count} files could not be deleted and are still on this computer:",
        "{count} arquivos não puderam ser apagados e continuam neste computador:",
    ),
    (
        "{count} files were already missing, so nothing was freed for them.",
        "{count} arquivos já não estavam aqui, então nada foi liberado por eles.",
    ),
    // Keyboard shortcuts.
    ("Find in the chat", "Pesquisar na conversa"),
    (
        "Reply to an earlier message",
        "Responder a uma mensagem anterior",
    ),
    (
        "Reply to a later message",
        "Responder a uma mensagem posterior",
    ),
    ("Copy the chosen message", "Copiar a mensagem escolhida"),
    ("React to the chosen message", "Reagir à mensagem escolhida"),
    ("Star the chosen message", "Favoritar a mensagem escolhida"),
    (
        "Forward the chosen message",
        "Encaminhar a mensagem escolhida",
    ),
    ("Delete the chosen message", "Apagar a mensagem escolhida"),
    ("Opened", "Aberta"),
    ("View once", "Visualização única"),
    (
        "For your privacy, it opens only on your phone",
        "Para sua privacidade, ela só abre no seu celular",
    ),
    (
        "It could not be fetched; open it on your phone",
        "Não foi possível baixá-la; abra no seu celular",
    ),
    (
        "View once: it goes once closed",
        "Visualização única: some ao fechar",
    ),
    ("Opens only once: on", "Abre só uma vez: ligado"),
    ("Let it be opened only once", "Permitir abrir só uma vez"),
    ("Edit photo", "Editar foto"),
    ("Discard changes?", "Descartar as alterações?"),
    (
        "The changes made to this photo will be lost.",
        "As alterações feitas nesta foto serão perdidas.",
    ),
    ("Keep editing", "Continuar editando"),
    ("Discard", "Descartar"),
    (
        "Could not edit this photo",
        "Não foi possível editar esta foto",
    ),
    ("Could not send:", "Não foi possível enviar:"),
    ("Redo", "Refazer"),
    ("Saving…", "Salvando…"),
    ("Done", "Concluir"),
    ("Crop", "Cortar"),
    ("Draw", "Desenhar"),
    ("Write", "Escrever"),
    ("Hide part", "Esconder parte"),
    ("Rotate", "Girar"),
    ("Mirror", "Espelhar"),
    (
        "Drag over what should not be seen",
        "Arraste sobre o que não deve aparecer",
    ),
    ("Free", "Livre"),
    ("Write something", "Escreva algo"),
    ("Undo a change to a photo", "Desfazer uma mudança na foto"),
    ("Redo a change to a photo", "Refazer uma mudança na foto"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}

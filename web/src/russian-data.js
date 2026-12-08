// The Russian trainer's data. Stress is marked with an accent on the
// stressed vowel (приве́т): Russian writing doesn't show it, but learners'
// books do, because where the stress falls changes how the vowels sound.
// ё is always stressed, so it gets no mark.

// [letter, sound, how to say it, example word, its meaning, note]
export const ALPHABET = [
  ['А а', 'a', 'a as in "father"', 'ма́ма', 'mum', ''],
  ['Б б', 'b', 'b as in "bat"', 'брат', 'brother', ''],
  ['В в', 'v', 'v as in "van"', 'вода́', 'water', 'Looks like B, sounds like V.'],
  ['Г г', 'g', 'g as in "go"', 'год', 'year', ''],
  ['Д д', 'd', 'd as in "dog"', 'дом', 'house', ''],
  ['Е е', 'ye', 'ye as in "yes"', 'есть', 'to eat', 'After a consonant it softens it: нет sounds "nyet".'],
  ['Ё ё', 'yo', 'yo as in "yonder"', 'ёж', 'hedgehog', 'Always stressed. Often printed without its dots, as е.'],
  ['Ж ж', 'zh', 's as in "pleasure"', 'жена́', 'wife', ''],
  ['З з', 'z', 'z as in "zoo"', 'зима́', 'winter', 'Looks like the number 3.'],
  ['И и', 'i', 'ee as in "meet"', 'и́мя', 'name', 'Looks like a backwards N.'],
  ['Й й', 'y', 'y as in "boy" (short)', 'май', 'May', 'The "short i": a glide, never a full vowel.'],
  ['К к', 'k', 'k as in "kit"', 'кот', 'cat', ''],
  ['Л л', 'l', 'l as in "bottle"', 'луна́', 'moon', ''],
  ['М м', 'm', 'm as in "map"', 'мир', 'world, peace', ''],
  ['Н н', 'n', 'n as in "net"', 'нос', 'nose', 'Looks like H, sounds like N.'],
  ['О о', 'o', 'o as in "or" (when stressed)', 'окно́', 'window', 'Not stressed, it sounds like a: молоко́ is "malako".'],
  ['П п', 'p', 'p as in "pet"', 'па́па', 'dad', ''],
  ['Р р', 'r', 'r, rolled', 'ры́ба', 'fish', 'Looks like P, sounds like R.'],
  ['С с', 's', 's as in "sun"', 'сыр', 'cheese', 'Looks like C, sounds like S.'],
  ['Т т', 't', 't as in "top"', 'торт', 'cake', ''],
  ['У у', 'u', 'oo as in "boot"', 'у́тро', 'morning', 'Looks like y, sounds like oo.'],
  ['Ф ф', 'f', 'f as in "fun"', 'фильм', 'film', ''],
  ['Х х', 'kh', 'ch as in Scottish "loch"', 'хлеб', 'bread', 'Looks like X, sounds like a rough h.'],
  ['Ц ц', 'ts', 'ts as in "cats"', 'цвето́к', 'flower', ''],
  ['Ч ч', 'ch', 'ch as in "chair"', 'чай', 'tea', 'Looks like a 4 the wrong way up.'],
  ['Ш ш', 'sh', 'sh as in "shop" (hard)', 'шко́ла', 'school', ''],
  ['Щ щ', 'shch', 'a long, soft sh, as in "fresh sheets"', 'щи', 'cabbage soup', 'Ш with a little tail.'],
  ['Ъ ъ', '(hard sign)', 'no sound: a tiny pause before е, ё, ю, я', 'подъе́зд', 'entrance (of a building)', 'Rare.'],
  ['Ы ы', 'y', 'an "i" said with the tongue pulled back', 'ты', 'you', 'No English sound like it: try saying "i" while smiling less.'],
  ['Ь ь', '(soft sign)', 'no sound: softens the consonant before it', 'мать', 'mother', 'мат (checkmate) and мать (mother) differ only by it.'],
  ['Э э', 'e', 'e as in "met"', 'э́то', 'this, it', 'A backwards Є.'],
  ['Ю ю', 'yu', 'yu as in "you"', 'юг', 'south', ''],
  ['Я я', 'ya', 'ya as in "yard"', 'я', 'I', 'Also the word for "I". Looks like a backwards R.'],
];

// [Russian, English, topic]
export const WORDS = [
  // ---- hello and goodbye
  ['здра́вствуйте', 'hello (polite)', 'Greetings'],
  ['приве́т', 'hi', 'Greetings'],
  ['до свида́ния', 'goodbye', 'Greetings'],
  ['пока́', 'bye', 'Greetings'],
  ['спаси́бо', 'thank you', 'Greetings'],
  ['пожа́луйста', 'please; you\'re welcome', 'Greetings'],
  ['да', 'yes', 'Greetings'],
  ['нет', 'no', 'Greetings'],
  ['извини́те', 'excuse me; sorry (polite)', 'Greetings'],
  ['до́брое у́тро', 'good morning', 'Greetings'],
  ['до́брый день', 'good afternoon', 'Greetings'],
  ['до́брый ве́чер', 'good evening', 'Greetings'],
  ['споко́йной но́чи', 'good night', 'Greetings'],
  ['как дела́?', 'how are you?', 'Greetings'],
  ['хорошо́', 'good; well; OK', 'Greetings'],
  ['пло́хо', 'badly; bad', 'Greetings'],
  ['меня́ зову́т…', 'my name is…', 'Greetings'],
  ['о́чень прия́тно', 'nice to meet you', 'Greetings'],
  ['я не понима́ю', 'I don\'t understand', 'Greetings'],
  ['повтори́те, пожа́луйста', 'please say that again', 'Greetings'],
  // ---- pronouns
  ['я', 'I', 'Pronouns'],
  ['ты', 'you (one person you know well)', 'Pronouns'],
  ['он', 'he', 'Pronouns'],
  ['она́', 'she', 'Pronouns'],
  ['оно́', 'it', 'Pronouns'],
  ['мы', 'we', 'Pronouns'],
  ['вы', 'you (polite, or more than one)', 'Pronouns'],
  ['они́', 'they', 'Pronouns'],
  // ---- questions
  ['кто', 'who', 'Questions'],
  ['что', 'what', 'Questions'],
  ['где', 'where', 'Questions'],
  ['куда́', 'where to', 'Questions'],
  ['отку́да', 'where from', 'Questions'],
  ['когда́', 'when', 'Questions'],
  ['почему́', 'why', 'Questions'],
  ['как', 'how', 'Questions'],
  ['ско́лько', 'how much; how many', 'Questions'],
  ['како́й', 'which; what kind of', 'Questions'],
  // ---- people and family
  ['мать', 'mother', 'People'],
  ['оте́ц', 'father', 'People'],
  ['ма́ма', 'mum', 'People'],
  ['па́па', 'dad', 'People'],
  ['брат', 'brother', 'People'],
  ['сестра́', 'sister', 'People'],
  ['сын', 'son', 'People'],
  ['дочь', 'daughter', 'People'],
  ['муж', 'husband', 'People'],
  ['жена́', 'wife', 'People'],
  ['ребёнок', 'child', 'People'],
  ['де́ти', 'children', 'People'],
  ['друг', 'friend (a man)', 'People'],
  ['подру́га', 'friend (a woman)', 'People'],
  ['челове́к', 'person', 'People'],
  ['лю́ди', 'people', 'People'],
  ['ба́бушка', 'grandmother', 'People'],
  ['де́душка', 'grandfather', 'People'],
  ['семья́', 'family', 'People'],
  // ---- numbers
  ['ноль', 'zero', 'Numbers'],
  ['оди́н', 'one', 'Numbers'],
  ['два', 'two', 'Numbers'],
  ['три', 'three', 'Numbers'],
  ['четы́ре', 'four', 'Numbers'],
  ['пять', 'five', 'Numbers'],
  ['шесть', 'six', 'Numbers'],
  ['семь', 'seven', 'Numbers'],
  ['во́семь', 'eight', 'Numbers'],
  ['де́вять', 'nine', 'Numbers'],
  ['де́сять', 'ten', 'Numbers'],
  ['оди́ннадцать', 'eleven', 'Numbers'],
  ['двена́дцать', 'twelve', 'Numbers'],
  ['два́дцать', 'twenty', 'Numbers'],
  ['три́дцать', 'thirty', 'Numbers'],
  ['сто', 'a hundred', 'Numbers'],
  ['ты́сяча', 'a thousand', 'Numbers'],
  // ---- time
  ['понеде́льник', 'Monday', 'Time'],
  ['вто́рник', 'Tuesday', 'Time'],
  ['среда́', 'Wednesday', 'Time'],
  ['четве́рг', 'Thursday', 'Time'],
  ['пя́тница', 'Friday', 'Time'],
  ['суббо́та', 'Saturday', 'Time'],
  ['воскресе́нье', 'Sunday', 'Time'],
  ['сего́дня', 'today', 'Time'],
  ['за́втра', 'tomorrow', 'Time'],
  ['вчера́', 'yesterday', 'Time'],
  ['сейча́с', 'now', 'Time'],
  ['день', 'day', 'Time'],
  ['ночь', 'night', 'Time'],
  ['неде́ля', 'week', 'Time'],
  ['ме́сяц', 'month', 'Time'],
  ['год', 'year', 'Time'],
  ['вре́мя', 'time', 'Time'],
  ['час', 'hour; o\'clock', 'Time'],
  // ---- colours
  ['кра́сный', 'red', 'Colours'],
  ['си́ний', 'blue (dark)', 'Colours'],
  ['голубо́й', 'blue (light)', 'Colours'],
  ['зелёный', 'green', 'Colours'],
  ['жёлтый', 'yellow', 'Colours'],
  ['чёрный', 'black', 'Colours'],
  ['бе́лый', 'white', 'Colours'],
  ['се́рый', 'grey', 'Colours'],
  // ---- food and drink
  ['вода́', 'water', 'Food'],
  ['чай', 'tea', 'Food'],
  ['ко́фе', 'coffee', 'Food'],
  ['молоко́', 'milk', 'Food'],
  ['сок', 'juice', 'Food'],
  ['хлеб', 'bread', 'Food'],
  ['сыр', 'cheese', 'Food'],
  ['мя́со', 'meat', 'Food'],
  ['ры́ба', 'fish', 'Food'],
  ['яйцо́', 'egg', 'Food'],
  ['суп', 'soup', 'Food'],
  ['я́блоко', 'apple', 'Food'],
  ['са́хар', 'sugar', 'Food'],
  ['соль', 'salt', 'Food'],
  ['за́втрак', 'breakfast', 'Food'],
  ['обе́д', 'lunch', 'Food'],
  ['у́жин', 'dinner', 'Food'],
  ['рестора́н', 'restaurant', 'Food'],
  ['меню́', 'menu', 'Food'],
  ['счёт', 'the bill', 'Food'],
  // ---- home and town
  ['дом', 'house; home', 'Places'],
  ['кварти́ра', 'flat; apartment', 'Places'],
  ['ко́мната', 'room', 'Places'],
  ['дверь', 'door', 'Places'],
  ['окно́', 'window', 'Places'],
  ['стол', 'table', 'Places'],
  ['стул', 'chair', 'Places'],
  ['кни́га', 'book', 'Places'],
  ['го́род', 'town; city', 'Places'],
  ['у́лица', 'street', 'Places'],
  ['магази́н', 'shop', 'Places'],
  ['вокза́л', 'railway station', 'Places'],
  ['аэропо́рт', 'airport', 'Places'],
  ['по́езд', 'train', 'Places'],
  ['маши́на', 'car', 'Places'],
  ['метро́', 'the metro', 'Places'],
  ['биле́т', 'ticket', 'Places'],
  ['гости́ница', 'hotel', 'Places'],
  ['апте́ка', 'chemist\'s; pharmacy', 'Places'],
  ['больни́ца', 'hospital', 'Places'],
  ['рабо́та', 'work; job', 'Places'],
  ['шко́ла', 'school', 'Places'],
  ['напра́во', 'to the right', 'Places'],
  ['нале́во', 'to the left', 'Places'],
  ['пря́мо', 'straight on', 'Places'],
  // ---- verbs
  ['быть', 'to be', 'Verbs'],
  ['есть', 'to eat', 'Verbs'],
  ['пить', 'to drink', 'Verbs'],
  ['говори́ть', 'to speak; to say', 'Verbs'],
  ['знать', 'to know', 'Verbs'],
  ['понима́ть', 'to understand', 'Verbs'],
  ['хоте́ть', 'to want', 'Verbs'],
  ['люби́ть', 'to love; to like', 'Verbs'],
  ['жить', 'to live', 'Verbs'],
  ['рабо́тать', 'to work', 'Verbs'],
  ['де́лать', 'to do; to make', 'Verbs'],
  ['чита́ть', 'to read', 'Verbs'],
  ['писа́ть', 'to write', 'Verbs'],
  ['идти́', 'to go (on foot, one way)', 'Verbs'],
  ['е́хать', 'to go (by transport, one way)', 'Verbs'],
  ['ви́деть', 'to see', 'Verbs'],
  ['слы́шать', 'to hear', 'Verbs'],
  ['спать', 'to sleep', 'Verbs'],
  ['смотре́ть', 'to watch; to look', 'Verbs'],
  ['ду́мать', 'to think', 'Verbs'],
  ['мочь', 'to be able to', 'Verbs'],
  ['покупа́ть', 'to buy', 'Verbs'],
  ['изуча́ть', 'to study (a subject)', 'Verbs'],
  // ---- describing things
  ['большо́й', 'big', 'Describing'],
  ['ма́ленький', 'small', 'Describing'],
  ['хоро́ший', 'good', 'Describing'],
  ['плохо́й', 'bad', 'Describing'],
  ['но́вый', 'new', 'Describing'],
  ['ста́рый', 'old', 'Describing'],
  ['краси́вый', 'beautiful', 'Describing'],
  ['интере́сный', 'interesting', 'Describing'],
  ['бы́стрый', 'fast', 'Describing'],
  ['лёгкий', 'easy; light', 'Describing'],
  ['тру́дный', 'difficult', 'Describing'],
  ['ру́сский', 'Russian', 'Describing'],
  ['о́чень', 'very', 'Describing'],
  // ---- little words
  ['и', 'and', 'Little words'],
  ['а', 'and; but (a contrast)', 'Little words'],
  ['но', 'but', 'Little words'],
  ['и́ли', 'or', 'Little words'],
  ['в', 'in; into', 'Little words'],
  ['на', 'on; at', 'Little words'],
  ['с', 'with', 'Little words'],
  ['без', 'without', 'Little words'],
  ['то́же', 'also; too', 'Little words'],
  ['здесь', 'here', 'Little words'],
  ['там', 'there', 'Little words'],
  ['уже́', 'already', 'Little words'],
  ['ещё', 'still; more; yet', 'Little words'],
  ['всё', 'everything; that\'s all', 'Little words'],
  // ---- for programmers
  ['компью́тер', 'computer', 'Programming'],
  ['програ́мма', 'program', 'Programming'],
  ['програ́ммист', 'programmer', 'Programming'],
  ['оши́бка', 'error; mistake', 'Programming'],
  ['файл', 'file', 'Programming'],
  ['па́мять', 'memory', 'Programming'],
  ['переме́нная', 'variable', 'Programming'],
  ['фу́нкция', 'function', 'Programming'],
  ['цикл', 'loop', 'Programming'],
  ['усло́вие', 'condition', 'Programming'],
  ['строка́', 'string; line', 'Programming'],
  ['ма́ссив', 'array', 'Programming'],
  ['указа́тель', 'pointer', 'Programming'],
  ['отла́дчик', 'debugger', 'Programming'],
  ['клавиату́ра', 'keyboard', 'Programming'],
  ['экра́н', 'screen', 'Programming'],
  ['сеть', 'network', 'Programming'],
  ['паро́ль', 'password', 'Programming'],
  ['пое́хали!', 'let\'s go! (Gagarin\'s word at launch)', 'Programming'],
];

// Typing Cyrillic on a Latin keyboard ("phonetic" typing): privet -> привет.
// Longest first, so shch beats sh beats s.
export const TO_CYRILLIC = [
  ['shch', 'щ'], ['yo', 'ё'], ['zh', 'ж'], ['kh', 'х'], ['ts', 'ц'], ['ch', 'ч'], ['sh', 'ш'], ['yu', 'ю'], ['ya', 'я'], ['ye', 'е'], ['eh', 'э'],
  ['a', 'а'], ['b', 'б'], ['v', 'в'], ['g', 'г'], ['d', 'д'], ['e', 'е'], ['z', 'з'], ['i', 'и'], ['j', 'й'], ['k', 'к'], ['l', 'л'], ['m', 'м'],
  ['n', 'н'], ['o', 'о'], ['p', 'п'], ['r', 'р'], ['s', 'с'], ['t', 'т'], ['u', 'у'], ['f', 'ф'], ['h', 'х'], ['c', 'ц'], ['w', 'щ'], ['y', 'ы'],
  ['q', 'я'], ['x', 'кс'], ['#', 'ъ'], ["'", 'ь'],
];

// Latin letters -> Cyrillic, keeping capitals and anything already Cyrillic
export function toCyrillic(text) {
  let out = '';
  let i = 0;
  const s = String(text);
  while (i < s.length) {
    let hit = null;
    for (const [lat, cyr] of TO_CYRILLIC) {
      if (s.substr(i, lat.length).toLowerCase() === lat) { hit = [lat, cyr]; break; }
    }
    if (!hit) { out += s[i]; i += 1; continue; }
    const upper = s[i] !== s[i].toLowerCase();
    out += upper ? hit[1][0].toUpperCase() + hit[1].slice(1) : hit[1];
    i += hit[0].length;
  }
  return out;
}

// Cyrillic -> Latin letters, to read along while the alphabet is new
const TO_LATIN = { а: 'a', б: 'b', в: 'v', г: 'g', д: 'd', е: 'e', ё: 'yo', ж: 'zh', з: 'z', и: 'i', й: 'y', к: 'k', л: 'l', м: 'm', н: 'n', о: 'o', п: 'p', р: 'r', с: 's', т: 't', у: 'u', ф: 'f', х: 'kh', ц: 'ts', ч: 'ch', ш: 'sh', щ: 'shch', ъ: '', ы: 'y', ь: "'", э: 'e', ю: 'yu', я: 'ya' };
export function toLatin(text) {
  return [...stripStress(text)].map((ch) => {
    const low = ch.toLowerCase();
    if (!(low in TO_LATIN)) return ch;
    const t = TO_LATIN[low];
    return ch !== low && t ? t[0].toUpperCase() + t.slice(1) : t;
  }).join('');
}

// For comparing answers: no stress marks, ё counts as е, case and spaces don't matter
export function stripStress(s) { return String(s).replace(/́/g, ''); }
export function sameRussian(a, b) {
  const n = (s) => stripStress(s).toLowerCase().replace(/ё/g, 'е').replace(/[.,!?…]/g, '').replace(/\s+/g, ' ').trim();
  return n(a) === n(b);
}

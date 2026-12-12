//! docs/spec/fields/sealed.yaml, Frozen: the body of every keyring op but the `Add` of an account
//! and the `Key`, which `carried` holds in whole entries, an invite's escrow and token, and a link
//! and a recovery code's members, each held to fixed bytes. Every body was written apart from
//! `crates/seal`, over OpenSSL, from the layouts docs/spec/sync/seal.yaml and
//! docs/spec/sync/keys.yaml state; the escrow, a wrap, whose encapsulation OpenSSL cannot write
//! from chosen randomness, was opened apart from it. A gate holds when the op this version builds
//! is written as its frozen bytes, those bytes decode whole to that op, and what the op carries
//! reads: a code opens, a label opens, a proof proves, a public is the one its seed derives.

use seal::layout::{Anchor, Kind, Member, Name, Op, Wrap};
use seal::{Code, Device, Entropy, Invitation, Key, Request};
use value::{Hex, Reader};

use super::{encoded, fail};

/// The audience row the vectors name.
const ROW: &str = "row-of-the-vector";
/// The host label the `Labeled` vector seals: 25 bytes as a codec string, padded to 26.
const LABEL: &str = "Büro-Mac of the vectors";

/// docs/spec/sync/keys.yaml, Rooted: the `Root` of the account of `user|34`, its member the
/// device of seed `[34; 32]`, with that device's public.
pub(super) const ROOT_ACCOUNT: &str = "\
    000007757365727c333400a09aa5f47a6759802ff955f8dc2d2a14a5c99d23be\
    97f864127ff9383455a4f00102c0093bf2babd335b79543cc751780b4908be2b\
    54f7ea6877661456e916570baad24334516acec35c0cfb0c8391187f740a7e5d\
    551f5e5963a9cc49f300cf50970646c11ee5db29aac6a76e852e66ba50eda4cc\
    83bb75428a8508b4601f62c08003185e331917195c748b260c39a3ca3bb74f44\
    94ddea06bd285d213245711098ddfb317bb10c7d0924909b00a17981890a1acf\
    155f39ca8339ab0b506192d4122da441b78b49afab504cc8c22fabe0ae6bba2f\
    b0ea068bda8a9f9038e37aa5a2056d224ab8fae0b79d4ab6c9c61bc1f9b1d5d7\
    b3361132285b81da412ea9b6671fe636d4f73939995760b3929a3bcccfc83a6d\
    b558954a9b07157ce2e24cce91ca56c570c4717aa1327f8653b6fce548d7e9a1\
    9ae4ceb1d16eb5c43ee3cb720658ad34c7139ef2c59d43008f5216a3f52f5de5\
    52b66a011227b1330acd146b3049e414435238db783772d81af2f0632ca94b1d\
    4155ffd6b189685400874c37893b315545fb76adac2c8c4a23c67bf57238c65e\
    f25057d2ac5d10937976386ad216bdedd32127bcc82f1333b62642e94c3ea4b8\
    aff8ac0c34847ad64105cdda78db2b740c8cad7b344381884a6f28817a9a5b2d\
    0247d633caaa71a7ffd19787ab8175d169c0e184ec204d6bc83cba1a93db3239\
    eb59b083bcba7e45cf602608cd6a8ead1079b3fb5bfde168342425de8c122787\
    c70e2a0b48a06e4beb3f93b834fde0897a10b10df7996602b3fe506f72e36e56\
    66ae977737c98438e9d336d4154dfd636b85658556d20140141a084c410fb610\
    9b538aaaeb99cd67063a4336149800d7549ce4f476c1fb5887a239999765dac6\
    0e5973cbb4eb3623c837021a8ed45b9a21654bb12ca16d1b83de1b6ef4c43ddd\
    7a553c035516a847d0f89b9c33a7673980c2d50b27d5244925534a0b1ddab657\
    8c414ee068b79aab32d6765418fb7a437c208f6910fa710dad1a0d5c8bad98a0\
    02d5a4abf506ad0d4030e1717048229ae59cb94de070bc711ee04a8a97551538\
    d3a0a5e4ce7ab663c9866b15e2829aab179d026f8613123338a83c8416ab7a9a\
    82da013d222746401f0d3ac0df6383aea9114c9723837285647aba40b205c171\
    cd7f1073b7d7603e93b569144618038c1e6670aa242ef5543e3d2bbdf15a6866\
    ab957d69c8dac06d2b059fbaa736a678a015c81cbcdb640206613147bec52c47\
    d877045d82c800ca15353627d423adcfdcbb8e531ab3663ba8878deb519b2b19\
    1695f651e0195ccc8cbecf32ada0607f66662db9c72ffea56b9e78364357afbb\
    a4826db23a2f8b689e87c3b652a5e477b014225a8ce2079dd55a86a244cff642\
    e78334dce771c85584abd1ad7065133dd1380b1ac905d801004d353d868f30a0\
    4424b767ba4c022e4b2ed63821b90aabed6a27a4a607da845e6b1b3b4fcc80bb\
    07458ffb3993f45083b83328f5a0bd506045c90493abaf96ea8db03777f6a312\
    9224a7304507f17899bd2b94854729df309b25583eed362d4510af0db094038b\
    43c6ccc7758b2492187f6c0804fe40bdf6f3b383f88789e00307d9b6aa868816\
    278a32906caa8bcd354914a904408b282738154ac1664036b382d90374d88a4d\
    a631b2bb04434725318137b39cc57a3b552d750d65217a489ce479a9219b2d47\
    1065f4c4c5dfddbbd90291ebdb5d02ebfbdf6c25e67419d3f66f59c1241821bf\
    db366f180bb846231d3ff8c7019b31";

/// docs/spec/sync/keys.yaml, Rooted: the `Root` of the audience `teams`, `row-of-the-vector`, its
/// member the account `[36; 32]`, with no public.
pub(super) const ROOT_AUDIENCE: &str = "\
    0001057465616d7311726f772d6f662d7468652d766563746f72032424242424\
    24242424242424242424242424242424242424242424242424242400";

/// docs/spec/sync/keys.yaml, Rooted, Generation, Hosted: the `Root` of the keyed audience row
/// `teams`, `row-of-the-vector`, its member the account `[36; 32]`, with no public: the third
/// `Name`, its keyed byte after the row.
pub(super) const ROOT_ROW: &str = "\
    0002057465616d7311726f772d6f662d7468652d766563746f72010324242424\
    2424242424242424242424242424242424242424242424242424242400";

/// docs/spec/sync/seal.yaml, Entries: the `Add` of the device of seed `[37; 32]` with its public,
/// no recipient and no via.
pub(super) const ADD_DEVICE: &str = "\
    0100bed7d2ab668da3efad613998f06f7abf7875f3a6b7677a9f3ce947d77d77\
    60a600000102c009bf722149825c69727c4342aa7795900b3a65f9f4235cbb40\
    f3013a884822f9f915f858872c2a4b0b6a3396bb9fa03977b74741f5cc0cd4eb\
    164202975f3c4e09faaabf9102f87ab2b8791a8710a73acbb04ce4b42ae21561\
    24bab5756865da9d423567b1eb1b9e16c0f2e7ca3c1c15018c3d8e132e55b29f\
    3f3c3e32643f13f835b43519bd59b6f2876f61280c373bb25734276ee13ab142\
    b90f02b68101b9201a781df0a45c034178e93f05a596e8f6142cc5c168d2ad73\
    5253fd910ad05326a3a565bcc57c77bb4d5c402528ec7d5eb1cc2ad08866c92e\
    1db767571a7e4f7cbaede71a5a1676ce1538f2a3b405d20ded588d4d7601c3e4\
    73f9324ad5195034e69ab7b2283ff58acd5aaacfc298ab25a09a5286d50b9e16\
    664b04457940a59a56e13a01841177145ecc33a47a9bcce2a0a36fb2424eb345\
    47fb14b8bb7b5ddbacd184b6d437188e6728745271db4c4b5d4ac7467c173e5b\
    7448b42358972dae782f23ea0ec7d42be7193b18d872d14a06cd41bdd7e14bb2\
    e8376f15cc92a50e5a5172897b7a8864ac6eba2bea7650c053b7b041aaa5451b\
    c5fa06d610a8a6e00bae95a31545b4b2f197ce41c3c0588ac30b3bbd7795ff83\
    32fdb03727f5b609f355f32273cc8530f7f95cb88b9ea4e91758a218b6d99dd4\
    915ebfd5710131a4b2427a0bf1a7c66754a0f4c615b3389436b87421067a9b84\
    75d6a75b041229d08ec848af6f1056f2866980b3ce3901800a7bb83d71361626\
    462fb3a1a54010fbd4776366bc4123a0277161bf07534a14ce4ffc4ae83235f2\
    f66e18315934199d15d92ce9302346e65b1cbbac64dc4b46327c793a18abc698\
    81b3c841e8a6bc158aa13caf088483f2b02097eb3f227780a34811edc27438f3\
    6960473bade6124d0883b9e1c3a6bbc73d2209d6f21abef4ac83c862272024a1\
    2b9efd791057a4352053b7753219b0d8066b6087e39b482673cf9ad271019087\
    793ac02772ad818363947314c0166b8f60cdaf5b03dd934a8939b58245b24675\
    1c899c11d137aeb667c129973242c91640155620c10ccb137af4234228002d9b\
    1c9b16b77ef6d2398414b54890c1a7927062a5c53d54011ab98a5e4c54efd7c0\
    91005f92da8265567f00d6857f52c1a48660b9826eae96c2137c3f92c9b78cd6\
    8f26577d82692d3ca050b4f3cd9804adc8e3b093a15c2fc8238d04c3aaf698d2\
    0946f526c45f04c7e3c615d6b61024a12e8b323fe589a3865172c7f136001110\
    477c10df9c6d85ca9838092ea35c4ebb9331cf3a9f7deb47dd4cad79c53b0770\
    3b8d588d01259548007e3b9b7afcac169a04026eb076b3d3285e377f825932fb\
    dc9e56c88d0b1a69b0416a6625bf7541845d59c177c37bfce6a244a55ff0d81e\
    9d0a0993d28302b138e5c1aad5dbc3c7368675410d9341977759b907b9b6b8f2\
    a7a4f8511fa033fc01cdf76c4a7a5426cd0077727110e0b16012533228b30695\
    44902fb67f2ca07e83404311757f5ac13e7720321d0815c0051f1100c97cab11\
    fe395e3820a259b157569b57b10a0f4cc89a4bf34d216c19aa66ce39bcc9964c\
    9912d4547ff221608b8b887a82a9c6119dd7b5e84077df17b706958d71ba1fa6\
    506f2247726f1c3ddfa1c236cfabc44b32a45332cab37d1b54b6ff1d106f5780\
    6e0d945ee64eae6c2e186212b082d78528551c12d268c48d565fa42b89a3c95f\
    c7f20dbb4b74517b";

/// docs/spec/sync/seal.yaml, Entries: the `Remove` of the member `[38; 32]`, a device.
pub(super) const REMOVE_DEVICE: &str = "\
    0200262626262626262626262626262626262626262626262626262626262626\
    2626";

/// That `Remove`, of a link member.
pub(super) const REMOVE_LINK: &str = "\
    0201262626262626262626262626262626262626262626262626262626262626\
    2626";

/// That `Remove`, of a recovery member.
pub(super) const REMOVE_RECOVERY: &str = "\
    0202262626262626262626262626262626262626262626262626262626262626\
    2626";

/// That `Remove`, of an account.
pub(super) const REMOVE_ACCOUNT: &str = "\
    0203262626262626262626262626262626262626262626262626262626262626\
    2626";

/// That `Remove`, of a sealer (docs/spec/sync/keys.yaml, Sealer).
pub(super) const REMOVE_SEALER: &str = "\
    0204262626262626262626262626262626262626262626262626262626262626\
    2626";

/// docs/spec/sync/keys.yaml, Trusted: the `Pin` of the root `[39; 32]`.
pub(super) const PIN: &str = "\
    0427272727272727272727272727272727272727272727272727272727272727\
    27";

/// docs/spec/sync/keys.yaml, Recovery: the `Reset` keeping the device of seed `[40; 32]`, with its
/// public.
pub(super) const RESET: &str = "\
    05e92eb6054fe9bc682a1bcf3b759f65ab38a4cfbd81c4d1f3342e4cc9cded8b\
    0b02c009d6aa486a41ac32c3a326cb5edc6a54ae6417e947cdd2f74df3a91320\
    24b2d2936c67a56e2d3657bf1cce7e729697c94dbf7481a678a1c00359905399\
    f5dcb87ff5a1464555af22b108b22200e415114c1e0544a2b93a5b2ab16ebc11\
    91dd1190fc7cb26262b94c1600374c31c9c065de2001af98b239216ae0199c0e\
    f853b2e56cb3f25319e4508b3c46b67c51fa058b99f792167463e3aa62a46a75\
    055102bd89564f97bc44263f2cd1814e8229445c1864b8b3f6b62da32c1cbec2\
    2c8649631d1391f628ac703cb6fcb3589173af31e6a0bae5a1f6813e5c13bd0b\
    90caf3d61513432993a607f2f12cae335b3d415d2f7c8f8b640ab07708738197\
    0e66874c7596659a762194b84906519906b3a0ccc46cb363fbf0a6e588374a94\
    4d6a61c15e2076265cbfb65a33f59b136d7b54bb098e2e8c62c39151ef0a4e3f\
    6305a9024fddb47e5f580908d2a15f5c33408cce73a07d892c0f3b42c062a028\
    d4e0709fc8412a70c0a843395f961f541ba6251c66a23954c7b55871d629fcbb\
    391007b7591118c44a964654846942875eb51aa6f291c875a58a97387615b424\
    6b78d6469ea28879c6c0595c4cc3bca634a5447433638fe56749cb079c65195a\
    7a998f6da04b2f07c8df12798004020232a229074f47978b70ba0aea129ac19b\
    b4401a42d4000f42484dd209732191488e051edd2020ea721a80e4b947b19caf\
    f1bf2d5037187b81471a640a321c9bf2744aa4b287e3137bb4c782417b0f4909\
    28640a58b60a2333821ef6aedef55f3c5004da8c7032b993743c5d1350881b38\
    2d5ad6329c6c895cbc2d2856a2555c13c42b3a8e163627e8506ae19ed68aad0a\
    d67a796ab2c3a1a5adc140da3a9387918a1784a98cb16abbe969181b5434c394\
    47d335a9381dd4fb9e3ba081a48c0edf9015255c8691419d83455494122f2271\
    199c11980010766c0c1504f44a51b187fca0590efa12569069dfe78470cabbf6\
    6a4c2fa2aa1186cb77d21cc3c900ae40041e33181421346e478e51c97b484518\
    dc6572e6d7a86b5393213132b2239cee2bc29256064e85633197bd68657334ac\
    9aefa4172fe68fb5531513e89784615d9da663cee314188cb4dd11c2c8aa1a50\
    0c1ea75cc6bcea8119bba278728490b844ed8ab9a1658cd22b7205aac3c90231\
    b5e8777f1bb87c938558d01559894efd016b832b6993d74016543c012a7810e8\
    804c86aa17e319e6d552e0a1cbc5f8061610c7feeac8598b0d6ec883a22b34e8\
    bc055b611adc1b8292451052233b13a334a07804f71b745e9c6d4458bdc8e213\
    908a4f1c044a33b484be2414020a617a86b1f1c14709b90d55c43ec2b17f4740\
    0744bb60fd037cd4e441a2e385e00cc9fca14062c4178fd128224c6ac2167ae4\
    b8712f0339cef5818e093f702875bf4b34f5b4bec68ba73765734e0c79a2e059\
    8ac0bd9fd3244862358e195ca23574807630ae0c557a165fe849c5e62c78dca6\
    1544e267062c1b08710c8297457cbb2743702a68f2c9fed6a44f53c148962f13\
    22066976cf0b151aac21ccfb79b8db1774d94013add7446bc92169eb46ec52a7\
    e3777e99869aa28a66f337365698a7f895689c569b531a19fc217ffb67ad7b47\
    6098aacbeb30e2658851ddc9b5ee0995f6a1963835d6a77e2eb4444c31732c59\
    ec0f3cc84b67a2c998f0f85e0674e7c508d6b883087f26a33a518d9a21ec4569\
    4184b25e";

/// docs/spec/sync/seal.yaml, Entries: the `Named` of the row `row-of-the-vector`.
pub(super) const NAMED: &str = "0611726f772d6f662d7468652d766563746f72";

/// docs/spec/sync/keys.yaml, Linked; docs/spec/sync/seal.yaml, Generational: the `Linked` of the
/// code the stream of seed `[41; 32]` draws second, sealed under the generation it draws first, in
/// the account `[42; 32]`: the link member the code derives, the sealed code, and that member's
/// public.
pub(super) const LINKED: &str = "\
    079f6439f08fbaaf78a710af12867a5fb0b832ac1add3feaa2e9b9af4033bf6a\
    8f243da7c4cd92abba8f65a64d5cddd9ab7ec26acc6bc758088d36379bc4f1a0\
    6dab5a67ed63f5b2fe2474677302c009e4fb3f76e182a4568e8c62a6235123bd\
    6cb4ece0ab126a605e64215cc8b939205d3be9b7b6fb231b5197c5c90f21db9c\
    032c635d62810e483be828022f0bcfc8923011dba511937250137c3210aaf985\
    56617cc70cea1eb4851dd29757897b01ba99a5c3ca983b994980990526820d75\
    3b04a88b695057c96131b52cd3cd89a7aa280030da29b56e1c445878b8587227\
    aa9a434647aab421a281cb67e8fa1fc716a685fa0edafc3b991a62751664535a\
    401a8562828bba21583c82d7152791cc66ec7f90ca1e9be0301915c4c81c362a\
    99ac4293c9da6250aa68608aa3b6ece56d2b11c94db6cf70c69d5baa96427353\
    2c65825a44795ce1a36d79b346d11b6645c60712568fba1263805cae988d40a3\
    2dd4475bf0466800077b0387cef5ec8e79d32047591f46113eda90631d8529e3\
    e976341a46397cbe3d5060814345d8961d2d9ac8d2f925e5700b2e50468e007d\
    177912ff4507155a2b187724ea65cfc377bb5ea628292054bc5256c7d9cea1d0\
    1af6ab0fdc8c9c17c5c571f946df3866a43cbd7e01b18e0500fbd6ce6b0b1700\
    53c529d5acf10b6ca2659f2ac05da7645b9c522c85a8b2aef9be16506f56581c\
    5315019bd301006b1b6e9c2676a7cb61950a4240857384acc610588cd4292e21\
    71195014e9cc2704921e8db092abea72099cb60b1b8e2ffbb626a105bcca6894\
    0b0a9fa60c6c609d71acb8af684e1627b97954000e0222ff2a74d5b460dc837d\
    4b8cc03eeb4bbdd1222064b7f6531912765ef557b04ab663aa1876ba38a1d0c2\
    417b87340fd50f77c768a42b5e6532772adbbb3c066ece635eda867d45f5520e\
    262851a2b05c21308bb92f398397bb321a02a921dc7cc0462a6e7d2018371956\
    ec539091c408737a69adbc171480be2f8917427ca6f5d993ba555bb1e2c36f09\
    c369a10a3ee622196b63c4701a61a65bb1d33c7eb14cdfa9b0d3013cf1a84c2c\
    ebaf57e5be47b22d0adc61afe0a036472766691aac8ccb639c3ea6502a0b7927\
    ba83455785558c9b66a42978470a265c4010a4fa00937698f5799da8c742d487\
    80835316a8d65f27d7392cb31bae8a9d600abf39022c3dca190d58a3dfc854c0\
    81a338f08f07c0938745b14de122be7c52e058c1aaf0170863078f4623ee45cb\
    00d72877a5722211a40e5486ce7634165a79f742b833b11e2185be9c231fb2a8\
    547a8bcad7c168db99360d62c72b622353d3cc9ea4a2beeb5f5f16a48910675a\
    fb334b117100b75443599f8f97a644815716f46b04a909b688bc0e16a016b55a\
    1d37030fb9490c55ccbae31824e0a9601763bdb95b28e3ca19a987cc113408c6\
    6768084dd71b5988f3bcc2543ff2a478f410871125c775079d638c2ca51c5d05\
    92647653537cf2787f05b3b00b5510738edf132e0298391c3b1b836c5b92e6a0\
    5ccc1518416143d276e0a5a1f68a1f34f002912848724a885f78679e3b72fa02\
    a206502ebe4c7508f26a7b1a88ece1957b89b3e920bad2014ca076640c01baf6\
    cc09969b7b987761fc65861e557e27f4a17c84774eea763a1aab4f45a105456f\
    1b5747b670825c6a4b4e075c4a786d4bdc9a8c1c505b78c3227377a5b21cf728\
    ab06366debf5ac97b263485806c07c81f9690fed507d6cf6d4e2a18b7b899069\
    5f3c827090ef4157d3651adf9604f09dc7221fc64b1547f1aef57d8b1a769d04\
    717d14871a11c0adc466ae1109f2c40b";

/// docs/spec/sync/keys.yaml, Codes: the code that `Linked` seals.
const LINKED_CODE: &str = "206ba53ca82e677a7dfc6ea26de65bd3";

/// docs/spec/sync/keys.yaml, Labeled; docs/spec/sync/seal.yaml, Generational: the `Labeled` the
/// device of seed `[34; 32]` signs in the account `[44; 32]`, its label sealed under the generation
/// the stream of seed `[43; 32]` draws first.
pub(super) const LABELED: &str = "\
    08cec4d6fa238769b274ca25242a0c0e5faf381c50244bc469a6d6c53c96c215\
    1d05e89ad7dc0a91422dcdd8c7839a25d317d98e2e122221";

/// docs/spec/sync/keys.yaml, Succeeded: the `Succeeds` of the root `[45; 32]` at length 300 and the
/// tip `[46; 32]`, 2 successions and 200 generations before it.
pub(super) const SUCCEEDS: &str = "\
    092d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d\
    2dac022e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e\
    2e2e2e02c801";

/// docs/spec/sync/keys.yaml, Approved; docs/spec/sync/seal.yaml, Requested: the `Approved` of the
/// device of seed `[47; 32]` in the account `[48; 32]`: its key, its request's proof and its
/// public.
pub(super) const APPROVED: &str = "\
    0a6e32c19741f0af8260612ae99fd13d8a38944722e08964dd239738f552a615\
    3b26a9735c1b6eaf7282d328e02eea08fe0d79429c5af17ef71e7de33c880068\
    8d02c0094d850c14d1c77c79a65471c739234d6ba315f6ec6cddb89fc0b4214d\
    ea6c48757a95772346a51c79d46a00fd4df2546c0ed90a743258826841005419\
    38bc6660727ed6910a86ccc0a4e424a92a2f48f7a5106a37aaa995bb78262324\
    31a327b5545c68dc6b3562936657bb833fe758eaba0239323c71497b00bb31ef\
    2baf5563429bd98b01368d9b540b0e9a8a0e0717db72707417015bf97f0b7abd\
    a187b8352b202e9bc166b30887e740295c4879246cdb636ccc6508e2f51b2e1b\
    69f050bc0c460a071c67e3a2118ce3a110295f38e7a504f971260b72d08c2221\
    d1b7512189c0f2601ee11f497699bfc35e18c109d3e60fa3485c188b718b8196\
    48476b0b28544e762540d7810f9c9c7c908ad3461c0ca191d362b39b514deb65\
    50f05457a344cd30e2a5a8a69b8351415172181795bcb78952db4076d39b245d\
    378c7f6462bd60558dc2aaa733b52ed2923f6729f7507d08e410e2a791f2babf\
    686aa5f6d3b1e4cc87b1e187dec2ad0c7261e7f353fe02c2070c4c1c5a265dd2\
    59f82a889c460a3795cd83160adebb7f5fe772e9381e3c65a365c698bb199a1f\
    112b9f781466145654012e2285ba7be704056971b8429070d6cb3fc88cee33a4\
    2bb7b2bc714979a91d0c469aba4c2c01179b178131abb0b4be94956fcccc1c57\
    66ca7b4792faa670a19440380d491a093c238c776a941baa5661cc06447ccefa\
    e711f69791e650345136cebf659f297a926d44b6aef8b6b760cf54639b830c88\
    0d449a50b39c0ce73f2917b725e95a6d5b3b70a340223860aca54808c36ac23a\
    357ce30607556de7c72c5dbbc19c8b70592a0dd6ac617f29264fd45356571ee3\
    384555c442de27423690c977aba3fe05b5cd92979eba33d13b4fcffc45333235\
    b45861ffa9192df3b918434c30e1838566ba51288e30e9986e9178c832b4e01b\
    aa99938c0219657fdc6bd7a4bc084219a3e02b36bc00c7f267c237962bb1498e\
    82bb1ffa5a005428a5e2bc1448632f4767b44b0297d7c75591b5d3f6c8c380c1\
    6541cc87cb200b6c0b7106adeeb96b73933a02eaa744a060badb9d4da876b14b\
    11eae0385a450bdbe7881601ab8529cd00ecb8a7a57374a37a49d781c6116c99\
    bb1875754c13c2767cfb84d40a8ae8e558014c89cbb573475cbd1b350529a29a\
    048c338c76ce49743756f036aeb91bac7459f708c85439165b692a1e03c3a661\
    5e3289015306c077ec7774d999095abb7c7024fb9881d85b26c0016e7392293d\
    5ab1b67486f49c71ae86bcd7d3113e35716736993f84c506a2434e6850d3d531\
    36ab5e8cd3850a20a4c653853a53bd6b3cbd5c35507bf74d3437b144f7644818\
    b01d9651b0dc8d97b2ae3ee2a11cd25d4f432460cbb9bd7c3136981770951d80\
    0752c9106f4f717c83825aaee8c90ce0ca227c3538dc5d9e89bfb1c301969b67\
    27852ac7ba7e2c91aa12b05e521b161b9a6c40370c1c4357a778c8a794688767\
    565e7c62ab30b1e1f418b79269f1c571fcc296f903744337a7131c6f5af04eed\
    ec6f800060c53bb1058b15c890135e133ec9564bbabb32127881a4cc5e7b5b37\
    5a4c9ad8494e7fb19d81e0a6e2b0688ce84e7296bae25360eb985ad0ea0ee8e4\
    1beceb8ff0c79f9eeadbd5c45d66c5dbd9df45d47c7c839ce46b4f06cbbe43b2\
    11b8e2475711f42ccf846b15b10e1a9f5d3e97dec825cc09b2ba8826923205ce\
    99e7e240";

/// docs/spec/sync/keys.yaml, Invited; docs/spec/sync/seal.yaml, Invitations: the `Invite` of the
/// invite of seed `[49; 16]`: its key and its escrow's recipient.
pub(super) const INVITE: &str = "\
    0b60b5b6a37f4249de3385d2f6c1ac837b437a4915cacd46838b7565f2b7420b\
    3f02c00914219608520496a33f96271aa6189589e40a58502efdc67f896802d4\
    c4b01e5b743c85c9e75bbbd7fb53dde3880d302bfd26ab0aa82f67f4b6b96865\
    e16bba1531027cd79397dabd031c9c1588a1df5237cc3a75a9d5a2fa2917f9f9\
    7d76a9c6b4c71ff4882f7e41bf47bb004bb3238218be61ab5278308e269c4946\
    23854fc4019e7cc1abd27385b9635ee7594e7848f4da0f00a1600670a5840ca6\
    55fac6a8ab1ac9bb17680276cd9913f3b778fd48a9d14a1af13ca8c266c38168\
    39d6e1b729a46801626e41ca38702495c40224b88a3ee83ca59e83af385bb735\
    7866a962bbeff0159b4a16f341a31f2673aee4b3f7857d767a4d476951c24828\
    ad9a1290673b49f4b7e6c4a309bc424ba77401aaa5d34591a0da39ceca88b47a\
    837ffb119356316ff33a1e170ea708779395787b2495d5a6cf83b76f0e3c4ff6\
    064947c18d6f0c2a1064ce1eba82011a6f9674a65e90c9dce318973027317b6e\
    afa49cbdf27144a565e8ec6ac2045827e06745b3339a396f880ac32a81ad98a6\
    3d03ba0a2b1454969656b8551fcdb3ad1a3b3c8d605d10280e2bf74c4bc4896a\
    dc2a23d5871673095188b0aad2b3656cb0b7580909bacbffb174b1c913e84575\
    12951d6c1250a4898fff04c6fee120c688a52c4ab7f7a3459493cbf6c31834c1\
    3a99da8bb14a5b3ab86b2b7021b801532ed2560e645f275853536b0d141712c7\
    5705d502ae66e3124f80cf17aa9b3a30aa0376a88bcc73723b66625ccfbf6682\
    316173ecf81fc0eb58f1b26b7d6b511bab818226b170274d62d63b2d767c80a4\
    1c2909b99c249572016973ba978de05323408ff5677e21e4a22a86a8d9b7a3d2\
    6c6a7dec2b72e02eb6777ca7910c84598b53944e2739a9f0657865da05a6b0a5\
    dddc96994a90eb090f43ba0b82e82b62f96498abbf198462a0d69507fb8f0ee2\
    9045f68e7d34b7b29092b60177930ca51238869fd556b6323e7d95cd9d434d58\
    e7aeb9215340baa6890abf91b87b5b507c1844ab09696c4cf2919b431f01f163\
    a841a8fd181b3bb4cfd84b26a88cbd6e838ec8673a978a3aa6138468ec71cb67\
    c91adb37c4a1cf6c58346cb0ae6e569fc929a04af3ac134388f9e503eb727ba3\
    7bcdb5457dbad6ce7fa45857c9b76e071650f44d7267cd946c7943d2c157c286\
    bf21868d6a51f3061c87c1571f437abf5502355bcc7e7667c724ca151052b69a\
    576c7c70de59ce9edc2813031f91dca338ab67fc07c9466c4880686fdf32923f\
    b731e1fc10365467193c4cbff321eda9b210981319c34cbf49bd2e1644af4605\
    9f527734e60339129056465eee337d9aa2b8ac9936944c696150116afa1bc049\
    1b6e1ccae9bb1580857d9cf867c3d849b4515f6fd482271582fa004aac100587\
    228148b0a65bf2ba29761c1f600bee2b1a20fb63ec58c3cfb5bb0d818f9cfb6b\
    ae65a51f44b05393720f187e8fd0147f4608e0c4c18d5b9a9c83060ba181c41c\
    61ea214fc8a79e86a50d5613479db93dc92c65e0b02b6a77a124f8cc7c3257e0\
    49ba6ca3753cf224e5ca492eb855770b94202a539ad75e2c763a6d6cad727332\
    db843b89f488ce2890487710d4b34b108021d6e596d135264f04055a4a835e31\
    795cab4caf83ca4665e3136b28ec770c410ba7bed532408b71be1b4fea51a248\
    bd3cef9fcf41a3fc3cd742e9aabc75a49fbf56a72ff112965d3ce3558dfb803f\
    db274b32";

/// docs/spec/sync/seal.yaml, Invitations: that invite's token.
const TOKEN: &str = "0011a52f3072e49a2c6667d939c7e8cf";

/// docs/spec/sync/keys.yaml, Invited: the `Invited` of the account `[50; 32]`, its recipient
/// `[51; 32]`, by the `Invite` `[52; 32]`, that invite's proof, and the inviter's anchor at length
/// 7 and the tip `[53; 32]`.
pub(super) const INVITED: &str = "\
    0c32323232323232323232323232323232323232323232323232323232323232\
    3233333333333333333333333333333333333333333333333333333333333333\
    3334343434343434343434343434343434343434343434343434343434343434\
    34f1c47cf7a5ef708d19fe6577d34e1c72178fd073f9b6b43df76aa9c8d58e7a\
    6e577f8ce72074907a04c0581fe07558c2e546367af632febe4527bea27e2d50\
    0607353535353535353535353535353535353535353535353535353535353535\
    3535";

/// docs/spec/sync/keys.yaml, Anchored: the `Anchor`.
pub(super) const ANCHOR: &str = "0d";

/// docs/spec/sync/keys.yaml, Invited; docs/spec/sync/seal.yaml, Wrapped: the escrow of the invite
/// of seed `[49; 16]`: the wrap, in the keyring `[55; 32]`, of the first key of the stream of seed
/// `[54; 32]` to the invite's recipient.
pub(super) const ESCROW: &str = "\
    02e00844202fb4a3d07034312c13b79db7eafde3928110be1e60baff4cd16238\
    cac08b4f0937671c005dc815e23a6943e0516ac578c2c036eca5af5e0a694c0f\
    c82f1c90ca00e1a3928e21c0910bb0518822ae421d2af0207402cbd98fc91ec4\
    b660165f6226f4d3d5b546b548723b3213aded362c677dbcc9949aa19727f7bb\
    30011f9d58354155799e51b0e3d1b3cdab2e8351bfcaded3e6e322a7c188fcfe\
    19f94cc7deb68227ef7504e5d81eff58dfc5e35baa154102de11051f82ac827e\
    341da71a843135d902ac2b0f6c3f9817a0c1ba8c5f86e33c289360fac3a1ed90\
    710da9d64a60d2f34b5f51daf17303077243b884a1663c123b2675638f7f77f2\
    1ed7cc021e8ede0843a7e07f1c763989e7f1532462aeeb021c163eaace143591\
    5909a7bd7a8031ba940516673a53e7eddeda2c3380165e5008a83c3243049caa\
    be73d9f0568cdb7fa31f7e1014600a6971855777f03fd19bc6e528692dcf2992\
    a298b33e7ba9ba8d878a8c1c99fb957738a819729da155a73726ba096cec7406\
    1f8511ee904db1367569074996e4aeb7f94a1abfa9e68b82f5427c8cb05bbe9d\
    9b601cc65674223b45edfe27c0fef520d2301e28d7505ef911f9af487e3951fd\
    0cbd724ffc1859492657343fc561e8f4ea96c27bb884c9d32df1c33f7fcce1dd\
    d6e554854812dbbcee48245d3cc6b54b248b71fc3c22bb5c332afb5ddf4f61b8\
    8b163b1044be92d85779934167d056ec8425a6610f597d58dca0d8a76bc559d0\
    d9bc8fd847d408bd1a68e6c746ce8e659e3ba92a0e2477bd43aad1a99fcda643\
    21fc8a447a434bfbcfea64f73849920f597ad266304ad5982d69891baf4a17b3\
    58be2c3ad39461a868c6f4b65a952bf2bb0002550bd02b2f4b9415ed0a69dcb1\
    19143febe60995d31022773dc34dfeab4327aae4978967471ae4513672737d9e\
    010004f0bd2f8795a0a903086e648a38ddb72d875d7bde8d746b64cc5355e2e0\
    d92a52b45ffaea99ec1fd9aac23e3f34dc1267ed7057b7192d154a0dfe3f3cae\
    b60dd1d043349467e8c15ffdfa42fcbd8356dfb0bb4b83d761f44c3e4ca19fd8\
    6323f0f9a8e2092fbf5b60775709d2c5f26b7f4b5454df2055e065476bccde93\
    86e9b0da4d363932e24d628ad8694c64bf96b6dd82cdd8252f7330d4e5ef5eb5\
    63d79f87676eb5e8cdb4faf33fabb531cee9fcf66b60fa306ebbe6e956292da3\
    e4c68276e4bb6e59ac61c69bb4f6493b745f17acebf2d29bd39dde879eb5467c\
    794629edde303eff152383c0d171850683324b10d7fd41895c294a2a8f00e8e4\
    ae3e5dbc989a3485e38eefc641e238a3bb9b3fdca18bf869677ee816dde2f462\
    9efac60568619af65438f8e213b41974694256497ee0c5a5bee8dc6e77ccfb8b\
    ad5dfadbc6d06e95cf2feab6ed16f0277b134989581cfad582608e460b5bcfa6\
    2dc26f90abb324c359ef7d40ec9b9bcd473aa5be2076d398fb9d77afc9789cad\
    57810798d28dfa2b112259668608a014f328e1992f1a2abe727a0947cbc501bd\
    ce25e115788be9c4ae1aed0cf6521c9d96354fc9ff851759ff0d79662e068b54\
    1c106d3057840a6033944ff22bf3714355279a5f5a769bbf89594e936113fb76\
    036975f238105ba3b870e09d31f212e13914ee43";

/// docs/spec/sync/keys.yaml, Codes: the key of the link member the code `[56; 16]` derives in the
/// account `[57; 32]`.
const CODE_LINK: &str = "a7db7e416037dc69929f4f49e23888085e0f84e7bb214cb2a6c3e0054eb71519";

/// docs/spec/sync/keys.yaml, Codes: the key of the recovery member that code derives there.
const CODE_RECOVERY: &str = "fc731f47600027c2c901da0aead444d1b038f4a299cc411400b9bc6a9d770eda";

/// The op `frozen` decodes to, whole.
fn read(frozen: &str) -> Option<Op> {
    let bytes = Hex::decode(frozen)?;
    let mut input = Reader::new(&bytes);
    let op = Op::decode(&mut input).ok()?;
    input.finish().ok()?;
    Some(op)
}

/// Whether `op` is written as `frozen`, byte for byte, and `frozen` decodes whole to it.
fn held(op: &Op, frozen: &str) -> bool {
    Hex::encode(&encoded(op, Op::encode)) == frozen && read(frozen).as_ref() == Some(op)
}

fn rooted() -> Result<bool, String> {
    let device = Device::new(&[34; 32]).map_err(fail)?;
    let account = Op::Root {
        name: Name::Account {
            user: "user|34".to_owned(),
        },
        member: Member {
            kind: Kind::Device,
            key: device.key(),
        },
        public: Some(device.holder().published().clone()),
    };
    let audience = Op::Root {
        name: Name::Audience {
            table: "teams".to_owned(),
            row: ROW.to_owned(),
        },
        member: Member {
            kind: Kind::Account,
            key: [36; 32],
        },
        public: None,
    };
    let row = Op::Root {
        name: Name::Row {
            table: "teams".to_owned(),
            row: ROW.to_owned(),
            keyed: true,
        },
        member: Member {
            kind: Kind::Account,
            key: [36; 32],
        },
        public: None,
    };
    Ok(held(&account, ROOT_ACCOUNT) && held(&audience, ROOT_AUDIENCE) && held(&row, ROOT_ROW))
}

fn added() -> Result<bool, String> {
    let device = Device::new(&[37; 32]).map_err(fail)?;
    let op = Op::Add {
        member: Member {
            kind: Kind::Device,
            key: device.key(),
        },
        recipient: None,
        via: Vec::new(),
        public: Some(device.holder().published().clone()),
    };
    Ok(held(&op, ADD_DEVICE))
}

fn removed() -> bool {
    [
        (Kind::Device, REMOVE_DEVICE),
        (Kind::Link, REMOVE_LINK),
        (Kind::Recovery, REMOVE_RECOVERY),
        (Kind::Account, REMOVE_ACCOUNT),
        (Kind::Sealer, REMOVE_SEALER),
    ]
    .into_iter()
    .all(|(kind, frozen)| {
        held(
            &Op::Remove {
                member: Member {
                    kind,
                    key: [38; 32],
                },
            },
            frozen,
        )
    })
}

fn reset() -> Result<bool, String> {
    let kept = Device::new(&[40; 32]).map_err(fail)?;
    let op = Op::Reset {
        keep: kept.key(),
        public: kept.holder().published().clone(),
    };
    Ok(held(&op, RESET)
        && matches!(read(RESET), Some(Op::Reset { public, .. }) if seal::named(&public) == *kept.holder().public()))
}

/// docs/spec/sync/seal.yaml, Generational: the frozen `Linked`'s code opens under its generation
/// to the code that derives the link member it names.
fn linked() -> Result<bool, String> {
    let mut entropy = Entropy::new([41; 32]);
    let generation = Key::fresh(&mut entropy).map_err(fail)?;
    let code = Code::fresh(&mut entropy);
    let root = [42; 32];
    let link = code.member(&root, Kind::Link).map_err(fail)?;
    let (nonce, sealed) = code
        .seal(&mut entropy, &root, &generation, &link.key())
        .map_err(fail)?;
    let op = Op::Linked {
        key: link.key(),
        nonce,
        sealed,
        public: link.holder().published().clone(),
    };
    let opened = matches!(
        read(LINKED),
        Some(Op::Linked { key, nonce, sealed, public })
            if seal::named(&public) == *link.holder().public()
                && Code::open(&root, &generation, &key, &nonce, &sealed)
                    .is_ok_and(|code| Hex::encode(code.bytes()) == LINKED_CODE)
    );
    Ok(held(&op, LINKED) && opened)
}

/// docs/spec/sync/seal.yaml, Generational: the frozen `Labeled`'s label opens under its generation
/// and its signer to the host's label.
fn labeled() -> Result<bool, String> {
    let signer = Device::new(&[34; 32]).map_err(fail)?.key();
    let mut entropy = Entropy::new([43; 32]);
    let generation = Key::fresh(&mut entropy).map_err(fail)?;
    let root = [44; 32];
    let (nonce, sealed) =
        seal::label(&mut entropy, &root, &generation, &signer, LABEL).map_err(fail)?;
    let opened = matches!(
        read(LABELED),
        Some(Op::Labeled { nonce, sealed })
            if seal::unlabel(&root, &generation, &signer, &nonce, &sealed)
                .is_ok_and(|label| label == LABEL)
    );
    Ok(held(&Op::Labeled { nonce, sealed }, LABELED) && opened)
}

/// docs/spec/sync/seal.yaml, Requested: the frozen `Approved`'s proof proves under the request of
/// the device it names, whose public it carries.
fn approved() -> Result<bool, String> {
    let device = Device::new(&[47; 32]).map_err(fail)?;
    let root = [48; 32];
    let request = Request::new(&device, &root).map_err(fail)?;
    let op = Op::Approved {
        member: *request.key(),
        proof: request.proof(&root).map_err(fail)?,
        public: device.holder().published().clone(),
    };
    let proved = matches!(
        read(APPROVED),
        Some(Op::Approved { member, proof, public })
            if member == device.key()
                && request.proves(&root, &proof)
                && request.names_public(&public)
    );
    Ok(held(&op, APPROVED) && proved)
}

/// docs/spec/sync/seal.yaml, Invitations: the frozen `Invite` names the key and the recipient its
/// seed derives, and the seed's token is the frozen one.
fn invite() -> Result<bool, String> {
    let invitation = Invitation::new([49; 16]);
    let op = Op::Invite {
        key: invitation.key().map_err(fail)?,
        recipient: invitation.holder().map_err(fail)?.published().clone(),
    };
    Ok(held(&op, INVITE) && invitation.token().map_err(fail)? == TOKEN)
}

/// docs/spec/sync/seal.yaml, Invitations: the frozen `Invited`'s proof proves under the invite's
/// key, for its `Invite` and its account, and for another account does not.
fn invited() -> Result<bool, String> {
    let invitation = Invitation::new([49; 16]);
    let key = invitation.key().map_err(fail)?;
    let (account, entry) = ([50; 32], [52; 32]);
    let op = Op::Invited {
        member: account,
        recipient: [51; 32],
        invite: entry,
        proof: invitation.prove(&entry, &account).map_err(fail)?,
        inviter: Anchor {
            length: 7,
            tip: [53; 32],
        },
    };
    let proved = matches!(
        read(INVITED),
        Some(Op::Invited { member, invite, proof, .. })
            if seal::proves(&key, &proof, &invite, &member)
                && !seal::proves(&key, &proof, &invite, &[9; 32])
    );
    Ok(held(&op, INVITED) && proved)
}

/// docs/spec/sync/keys.yaml, Invited; docs/spec/sync/seal.yaml, Wrapped: an invite's escrow is
/// written again byte for byte, and its frozen bytes decode and open to the generation under the
/// invite's recipient, and under a device's do not.
fn escrowed() -> Result<bool, String> {
    let invitation = Invitation::new([49; 16]);
    let holder = invitation.holder().map_err(fail)?;
    let mut entropy = Entropy::new([54; 32]);
    let key = Key::fresh(&mut entropy).map_err(fail)?;
    let root = [55; 32];
    let wrap = seal::wrap(&mut entropy, &root, holder.published(), &key).map_err(fail)?;
    let written = Hex::encode(&encoded(&wrap, Wrap::encode)) == ESCROW;
    let device = Device::new(&[34; 32]).map_err(fail)?;
    let opened = Hex::decode(ESCROW)
        .and_then(|frozen| Wrap::decode(&mut Reader::new(&frozen)).ok())
        .is_some_and(|frozen| {
            seal::unwrap(&holder, &root, key.id(), &frozen)
                .is_ok_and(|opened| opened.id() == key.id())
                && seal::unwrap(device.holder(), &root, key.id(), &frozen).is_err()
        });
    Ok(written && opened)
}

/// docs/spec/sync/keys.yaml, Codes: a code derives its link member and its recovery member, each
/// under its kind's label and its account's root, and no member of another kind.
fn coded() -> Result<bool, String> {
    let code = Code::new([56; 16]);
    let root = [57; 32];
    let member = |kind| {
        code.member(&root, kind)
            .map(|member| Hex::encode(&member.key()))
    };
    Ok(member(Kind::Link).map_err(fail)? == CODE_LINK
        && member(Kind::Recovery).map_err(fail)? == CODE_RECOVERY
        && member(Kind::Device).is_err())
}

/// docs/spec/fields/sealed.yaml, Frozen: one gate an op body, an invite's escrow and a code's
/// members.
pub(super) fn bodies() -> Result<[(&'static str, u64); 15], String> {
    let pin = held(&Op::Pin { root: [39; 32] }, PIN);
    let named = held(
        &Op::Named {
            row: ROW.to_owned(),
        },
        NAMED,
    );
    let succeeds = held(
        &Op::Succeeds {
            root: [45; 32],
            length: 300,
            tip: [46; 32],
            successions: 2,
            generations: 200,
        },
        SUCCEEDS,
    );
    Ok([
        (
            "Root's body is its frozen vector, an account's, an audience's and a row's",
            u64::from(rooted()?),
        ),
        (
            "Add's body of a device with its public is its frozen vector",
            u64::from(added()?),
        ),
        (
            "Remove's body is its frozen vector, for each kind of member",
            u64::from(removed()),
        ),
        ("Pin's body is its frozen vector", u64::from(pin)),
        (
            "Reset's body is its frozen vector, its public named",
            u64::from(reset()?),
        ),
        ("Named's body is its frozen vector", u64::from(named)),
        (
            "Linked's body is its frozen vector, its code opening to the link member's",
            u64::from(linked()?),
        ),
        (
            "Labeled's body is its frozen vector, its label opening",
            u64::from(labeled()?),
        ),
        ("Succeeds's body is its frozen vector", u64::from(succeeds)),
        (
            "Approved's body is its frozen vector, its proof proving",
            u64::from(approved()?),
        ),
        (
            "Invite's body is its frozen vector, its token the seed's",
            u64::from(invite()?),
        ),
        (
            "Invited's body is its frozen vector, its proof proving",
            u64::from(invited()?),
        ),
        (
            "Anchor's body is its frozen vector",
            u64::from(held(&Op::Anchor, ANCHOR)),
        ),
        (
            "invite's escrow is its frozen vector and opens under the invite's recipient alone",
            u64::from(escrowed()?),
        ),
        (
            "code's link and recovery members are the frozen keys",
            u64::from(coded()?),
        ),
    ])
}

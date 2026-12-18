// Generated from Unicode 17 DerivedCoreProperties.txt.
// Copyright © 1991-2025 Unicode, Inc. See Licenses/NOTICES.md.
import Foundation

func identifierFlags(_ cp: Int) -> UInt8 {
    let page = cp >> 8
    guard page < 1024 || page == 0xE00 || page == 0xE01 else { return 0 }
    let index = Int(idTable[page < 1024 ? page : page - 0xE00 + 1024])
    let packed = idTable[1026 + index * 64 + ((cp & 255) >> 2)]
    return (packed >> ((cp & 3) * 2)) & 3
}

private let idTable = Array(Data(base64Encoded: """
AAECAwQFBgcICQoLDA0ODxABERITARQVFhcYGRobARwdHh8fHx8fHx8fHx8gIR8fIiMfHwEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEkAQEBAQEB
AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQElASYn
KCkqKwEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEsHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fAS0u
AS8wMTIzNDU2NwE4OTo7PD0+P0BBQkNERUZHSElKS0xNTk9QAQEBUVJTHx8fHx8fHx8fVAEBAQFVAQEBAQEBAQEBAQEBAQFWAQFXHx8fHx8fHx8f
Hx8fHx8fHx8fHx8fHx8fHx9YHx8fHx8fAQFZWh9bXF0BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBXl8fHx8fHx8fHx8fHx8fHx8fHx8fHx8f
Hx8fHx8fHx8fHx9gAWFiHx8fHx8fHx8fYx8fHx8fHx8fHx8fHx8fH2QfH2UfZmcfaGlqax8fbB8fHx9tbm9wH3Fyc3R1dh8fHx93Hx8fHx8fHx8f
Hx8fZB8fHx8BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB
AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB
AQEBAQEBeAEBAQEBAQEBAQEBAQEBAQEBeQEBAQEBAQEBAQEBAQEBAQEBAQEBAXoBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBewEBfB8fHx8f
Hx8fHwEBfR8fHx8fAQEBAQEBAQEBAQEBAQEBAQEBAX4BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAX8fHx8fHx8fHx8fHx8fHx8fHx8f
Hx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8f
Hx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8f
Hx8fHx8fHx8fHx8fHx8fHx+AAAAAAAAAAAAAAAAAqqoKAPz//////z+A/P//////PwAAAAAAAAAAAAAAMAAAjDAA//////8//////////z//////
////////////////////////////////////////////////////////////////////////////////////////////////////////////////
//////////////////////////////////8P8P//DwAAAP8DADMAAAAAqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqv/z8M8AsD/z/////8//
/////////////////////////8//////////////////////////////////////////////j6rw////////////////////////////////////
///////////////////8//////////8/DAD/////////////AwCoqqqqqqqqqqqqqoooigAA////////P8A/AAAAAAAAAKqqKgD/////////////
v6qqqqqqqqoK8P7///////////////////////////////+sqoKqvqL6qqr6wwAAAAD7/////////6qqqqqqqir8////////////////////////
////r6qqDgAAAKqq+v////////+/qqoPMAj//////6+6qqqrqwoAAAAA////////qwD//z8A/////////P8AgKqq/////////////6+qqqqqqoqq
qqqqqqqqqv////////////////+vrqqqqqqrqv//r6Cqqvz///+r/P/Dw///////8/8z8A+uqoKCOgCAAM+voKqqDwAAI6j8P8DD///////z//M8
D6IqgIIKCAD8MwCgqqr6CwAAqPz/z8////////P/8/wPrqqKigoDAAAAr6CqqgAArKqo/P/Dw///////8//z/A+uqoKCCgCoAM+voKqqDAAAAOD8
P/DzDzzzwAM/8P//D6AqoKIKA4AAAACgqqoAAAAAqv7/8/P///////P///8PrqqiogoAKD8Pr6CqqgAAAACr/P/z8///////8////A+uqqKiCgAo
AD+voKqqvAAAAKr///Pz////////////v66qoqI6AL8AwK+gqqoAAPD/qPz///8/8P//////z///DP8/IICqIqqqAKCqqqAAAAD8////////////
///7qioA/7+qKqqqCgAAAAAAAAAAADzzP////////8z///uqqg7/M6oqqqoK/wAAAAAAAAAAAwAAAAAACgCqqgoAAIgIoP///P//////////A6iq
qqqqov+rqqqoqqqqqqqqqqoCACAAAAAAAAAAAAAAAAAAAP////////////+/qqqqquqqqgoA/6/6r66+qvqr/v//r6qquqqqqgr////////////P
AAz/////////////P//////////////////////////zD/8/8w//////////////8w////////////MP/z/zD////z////////////////////MP
/////////////////////z+oAACoqgoAAAD/////AAAAAP///////////////////////////w//D/z/////////////////////////////////
///////////////////////////////////////////////////////////////////////////////////////D//////z//////z8A////////
////////////////P/D//wMA/////68KAMD/////rwIAAP////+vAAAA////86MAAAD/////////////////qqqqqqqqqqrAAAuqqgoAAAAAAAAA
gIqqqgoA/////////////////////////////wMA/////////////zsA//////////////////////8PAAD/////////P6qqqgCqqqoAAKCqqv//
//////8P/wMAAP//////////////AP///////w8AqqoqAAAAAAAAAAAA//////+/qgD/////////////////q6oqqqqqqqqqqoKqqgoAqqoKAADA
AACqqqqKqqqqqqqqqgqqqqoAAAAAAKr+//////////////+qqqqq/v8DqqoKAAAAgKqqAAAA6v////////+rqqr6qqr6/////////////6+qqqoA
AAD///////////+qqqqqqgAAqqoK/Kqq+v//////////D///PwD/////////////P/wAAAAAKqqqqqqq/vv/vjoA////////////////////////
////////////////////////////////////////qqqqqqqqqqqqqqqqqqqqqv//////D/8P////////////D/8P///MzP////////8P////////
//////////P/M/Dz/wP/8P8A////A/Dz/wMAAAAKAAAAAAAAAAAAAACAAgAAAAACAAAAAAAADAAAwAAAAAD///8DAAAAAAAAAAAAAAAAqqqqAgio
qqoCAAAAMMDw//8M/w8AM/P///8P/wD8DzAAAAAA/////////////wMAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD/////////////////////////////////////////////
//////////////////////////////8DwL/6AAAA////////////zwAM//////////////////8AwAAAAID//////z8AAP8//z//P/8//z//P/8/
/z+qqqqqqqqqqgD8AAAAAAAA/P+vqvwP/wP8//////////////////////////8/6P/8////////////////////////////v/8A/P//////////
///8/////////////////////////////z8AAAAA//////////8AAAAAAAAAAAAAAAD/////////////////////////////////////////////
////////////////////////AAAAAAAAAAAAAAAAAAAAAP//////////////////////////////////////////////AwAAAAAAAAAAAAAAAAAA
AAD//////////////w////8D/////6qq+gAAAAAA//////////////+/AKqqyv////////+v//////////////////////////8KAAAAAAAAAADA
///w/////////////////////////////////8P//////////////////////////wMAAAAA/P///+/vv///////v6oAAgAAAAD/////////////
////AAAA+v///////////////6qqqqoKAACqqgoAqqqqqvr/wLyqqvr///////+vqgr//////7+qqqoAAAD/////////A6r//////////////7+q
qqoCAADAqqoKAP/7//+qqvo//////////////6uqqioAAL///wqqqgoA//////8/sPr///////////////+uvv6vOwAAAAAAwA///7+q8CsAAPw/
/D/8PwAA/z//P/////////////8/////DwD/////////////////////////////////////v6oqCqqqCgD/////////////////////////////
/////////////////////////wAAAP//////P8D///////////////8A////////////////////////////////////D///////////////////
////////////////DwAAAAAAAAAAAP8/AADA/wDs///z//8//zPP8///////////////////////////////////DwAAAAAAAADA////////////
//////////////////////8PAAAAAP/////////////////////w/////////////////wAAAAAAAAAAAAD///8AqqqqqgAAAACqqqqqgAIAAAAA
AKgAAAAAAAAAAP/z////////////////////////////////////////////AwAAAACqqgoA/P//////P4D8//////8/AAD4////////////////
////////////P/D/8P/w//ADAAAAAAAAAAD////8//////8//////z/P////D////w8AAAAAAAAAAP//////////////////////////////////
/////z8AAAAAAAAAAAAAAAAAAAAAAP////////////////8DAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAA/////////wP///////////////8DAAAAAgAAAAAAAAD//////////wAAAPz///////8/AP///////////68qAP//
//////8P////////////AP///A8AAAAAAAAAAAAA////////////////////////////////////////////////////D6qqCgD///////////8A
////////////AP////////////8AAP////////////////8AAAD//z////8//z/P///P////z//PA/////////////////8AAAD/////////////
////PwAA//////8PAAD//wAAAAAAAP/P//////////////P/PwAAAAAAAAAAAAAAAAAAAAAA/w/z/////////////88Dw///////DwAA//////8/
AAD/////////PwAAAAAAAAAAAAAAAAAAAAD/////Pw8AAP//////DwAA////////DwD///////8PAAAAAAAAAAAA//////////////////8A8AAA
AAAAAAAAAAAAAAAAAACrKACq//z8////////DyqAAAAAAAAAAAD/////////A/////////8DAAAAAAAAAAD///z///////8rAAAAAAAA////////
/////////w8AAP//////DwAA/////z8AAAD/////DwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP///////////////////////wMAAAAAAAAA
AAAAAAAA////////////////PwAAAP///////////////z8AAAD///////////+qAACqqgoAqqr6////////D6jK//////8PAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD/////////////jwIPAAAA8P8AAAAAAAAAAAAAAACgqv//
//////8DAMAAAP//////r6qqAgAAAAAAAAD/////rwoAAAAAAAAAAAAA//////8DAAAAAAAA//////8/AADq/////////////////6qqqioAAAAA
AAAAoKqqvg4AgOr//////////////6qqKgAgAAAA////////AwCqqgoA6v//////////v6qqqqKqqgDrAAD//////////78wAADq////////////
//+/qqqq/gOooqqqOgMAAAAAAAAAAP/////P////////qqqqAOALAAAAAAAAAAAAAAAAAAAA/z/zz////8///wMA//////////////+/qqoqAKqq
CgCq/P/Dw///////8//z/I+uqoKCCgOAAPyvoKoCqgIAAP//zzD////////////PqqoiiCqq7gAAACgAAAAAAAAA/////////////////6uqqqrq
PwCqqgrgDwAAAAAAAAD///////////////+qqqqqqs8AAKqqCgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA////////
//////+/qgqqqgIAAAAAAP8KAAAAAAAAAAD///////////////+qqqqqAgMAAKqqCgAAAAAAAAAAAP////////////+/qqqqAwCqqgoAqqqqqqoA
AAAAAAAA////////P6iqqqoAqqoKAP8/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP//////////////qqqq
KgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD/////////////////////qqoKAAAAAMD/Pwz//zz///////+qioLqrgAAAKqqCgAAAAAAAAAAAAAA
AAAAAAAA///w////////////q6qgqs4CAAAAAAAAq6rq////////////v6q6KgCAAACrqqr//////////////6+qqqoKDAAAAAD/////////////
//////////8DAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAKqqAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP//////////AwAAAKqqCgD///P/////////
/7+qKqqqAwAAAKqqCgAAAAAA8P////////+gqqqqqqqoqqoqAAAAAAAAAAAAAAAAAAAAAAAA/z/P////////////qyogiqq6AACqqgoA/8/z////
/////68qiqoDAKqqCgD//////////////wCqqgoAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAA/////78qAAC6////8///////////qiqgKgAAAKqqKgAAAAAAAAAAAAAAAAAAAAAAAAAAAAMAAAAAAAAAAAAAAAAAAAAAAAAA////////
//////////////////////////////////////////8PAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP//////////////////////////////////
/z8AAAAA/////////////////////////////////////////////////////////////////wAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA////////////////////////////////AwAAAP//
/////////////wAAAAD+v6qqqgoAAP//////////////////////////////////////////////////////////////////////////////////
/////////////////////////////////////////////////////z8A//////////////////////8/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAP////////+vqqqqqqqqCgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAD//////////////////wMA/////////z+qqgoA/////////////////////////z+qqgoA/////////w+qAgAA////////////////qioAAP8A
AACqqgoAwP//////APz/////AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD//////////////wOqqgoAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/////////////////////wAAAAAAAAAA////////w////////wAAAAAA
AAAAAAAA////////////////////////P4CrqqqqqqqqqqqqqqqqqgCA6v///wAAAAAAAAAAAAAAAAAAAADPAgAA+j8AAP//////////////////
////////////////////////////////////////////////////DwAAAAAAAAAAAMD/////////PwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP//
//////////////////////////////////8/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAA//z/PP//////////PwAAADAAAAAAAAAAPwwAAAD/AAD/////////////////////////////////////////////////////////////
//////////////////////////////////////////////////////////////////////8A//////////////////////////////////8/AP//
/wP//wMA//8PKAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAKqqCgCqqqqqqqqqqqqqqgqqqqqqqioAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAKgKqCoAgKoqqKoAAAAAAAAAoAoAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACgAgAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD////////////////////////////z///////////////////////zMDz88///
z/z//P///////////////////88//P/z//P////////PP/8z8P/z////////////////////////////////////////////////////////////
////////////////////////////////////////////////////D/////////P//////z//////////P/////////P/////////8///////P///
//////8/////////8//////////z//////8///+gqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqiqAqqqqqqqqqqqqqqqqAgAIAAAAAgAAAACAqqiq
qqoAAAAAAAAAAAAAAAAAAAAAAAAAAP////////8/APw/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AACqKqqqqqqCqoqiKgD///////////////////8PAAAAAAAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA//////////////8Dqur/D6qq
CjAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP//
//////8vAAAAAP//////////////qqqqCgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA////////
/6qqqgoAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP////////+vq6oqAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAP////////8/v+//r/8LAPAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAP8//zz///8//////////////////////////////////////////////////////////////////wMAAKoq
AAAAAAAAAAAAAP//////////////////////quoAqqoKAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD//P///////zzD
/P8//8wAMMDM/DzDzMw8wz//P//8M///z/////8A/PzP/////wAAAAAAAAAAAAAAAAAAAAAA////////////////////////////////////////
//////////////////////////////////8AAAAAAAAAAP////////8P////////////////////////////////////////////////////////
////////////////////////////////////////////////////////////////////////////D///////////////////////////////////
//////////////////////////////////////////////////////////////////8DAAAA////////////////////////////////////DwAA
AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD/////////DwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAA////////////////////////PwD/////////////////////////////////////////////////////////////
/////////////////////////////////////w8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACqqqqqqqqqqqqqqqqqqqqqqqqqqqqq
qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqoAAAAA
""", options: .ignoreUnknownCharacters)!)

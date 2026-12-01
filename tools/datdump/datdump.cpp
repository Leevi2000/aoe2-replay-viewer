// Minimal dumper: load a genie .dat and emit id->name JSON for units + researches.
#include <genie/dat/DatFile.h>
#include <genie/Types.h>
#include <iostream>
#include <fstream>
#include <map>
#include <string>

static std::string esc(const std::string &s) {
  std::string o;
  for (char c : s) {
    switch (c) {
      case '"': o += "\\\""; break;
      case '\\': o += "\\\\"; break;
      case '\n': o += "\\n"; break;
      case '\t': o += "\\t"; break;
      case '\r': break;
      default:
        if (static_cast<unsigned char>(c) < 0x20) { /* skip control */ }
        else o += c;
    }
  }
  return o;
}

int main(int argc, char **argv) {
  if (argc < 3) { std::cerr << "usage: dump <in.dat> <out.json>\n"; return 2; }
  genie::DatFile df;
  df.setGameVersion(genie::GV_C2); // base: resolves FileVersion (e.g. VER 8.9) automatically
  try {
    df.load(argv[1]);
  } catch (const std::exception &e) {
    std::cerr << "load failed: " << e.what() << "\n";
    return 1;
  }

  struct Entry { std::string internal; int str_id; int standing_graphic; };
  std::map<int, Entry> units; // union across civs, first seen per id
  for (auto &civ : df.Civs)
    for (auto &u : civ.Units)
      if (u.ID >= 0 && !units.count(u.ID))
        units[u.ID] = Entry{u.Name, u.LanguageDLLName, u.StandingGraphic.first};

  std::ofstream o(argv[2]);
  o << "{\n  \"version\": \"" << esc(df.FileVersion) << "\",\n";
  o << "  \"units\": {";
  bool first = true;
  for (auto &[id, e] : units) {
    o << (first ? "" : ",") << "\n    \"" << id << "\": {\"internal\": \""
      << esc(e.internal) << "\", \"str\": " << e.str_id
      << ", \"gfx\": " << e.standing_graphic << "}";
    first = false;
  }
  o << "\n  },\n  \"techs\": {";
  first = true;
  for (size_t i = 0; i < df.Techs.size(); ++i) {
    auto &t = df.Techs[i];
    if (t.Name.empty() && t.LanguageDLLName == 7000) continue;
    o << (first ? "" : ",") << "\n    \"" << i << "\": {\"internal\": \""
      << esc(t.Name) << "\", \"str\": " << t.LanguageDLLName << "}";
    first = false;
  }
  o << "\n  },\n  \"graphics\": {";
  first = true;
  for (size_t i = 0; i < df.Graphics.size(); ++i) {
    auto &g = df.Graphics[i];
    if (g.ID < 0) continue;
    o << (first ? "" : ",") << "\n    \"" << g.ID << "\": {\"name\": \""
      << esc(g.Name) << "\", \"file\": \"" << esc(g.FileName) << "\", \"slp\": " << g.SLP << "}";
    first = false;
  }
  o << "\n  }\n}\n";
  std::cerr << "ok: version=" << df.FileVersion << " civs=" << df.Civs.size()
            << " units=" << units.size() << " techs=" << df.Techs.size() << "\n";
  return 0;
}

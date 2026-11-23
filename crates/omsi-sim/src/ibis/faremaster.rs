//! The S&B Faremaster ticket machine of the MB O530 Facelift (`script\Faremaster\Faremaster.osc`),
//! typed the way its driver does it.
//!
//! The Faremaster holds the route itself: every frame it copies its own
//! `Faremaster_RouteIndex` into `IBIS_RouteIndex` and its stop counter into `IBIS_busstop`,
//! and it announces the stops and turns the route round at the terminus from them. Its route
//! is set only by its own keypad, so a duty written into the IBIS variables was overwritten in
//! the next frame by the -1 the machine starts with, and every stop of Ahlheim 5 announced
//! only "_#terminus". The search for the stock units' keys finds nothing to type on it either:
//! its number keys only hand a key code to a macro, which reads the typed number from a string.
//!
//! So the machine is known by its own triggers and variables and walked through its screens:
//! the boot (mode 0, about 25 s, waited for by the game: see [`faremaster_came_up`]), the main
//! page (1: a tap on the screen), the log-in (2: any number of 10 or more and OK), the main
//! menu (3: the line and route as one number, `line × 100 + route`, and OK), the stops list
//! (4). From the stops list, or a page of its menu, `UMenu_1` goes back to the main menu; the
//! keypad keeps the last number typed, so it is cleared with DEL first. A route the depot file
//! lacks shows an error (900) and is not pressed on the bus at all. The keys are pressed by
//! their triggers, which also works on the 2016 models whose cockpit has no Faremaster keys -
//! only for the player's duty (`duty`), never for a bus the driver could not type on.

use super::*;

/// The number the driver logs in with (any of 10 or more is taken).
const LOGIN: &str = "1234";
const SCREEN: &str = "cp_Faremaster_Mainklick";
const DIGIT: &str = "cp_Faremaster_Keypad";
const OK: &str = "cp_Faremaster_Keypad_OK";
const DEL: &str = "cp_Faremaster_Keypad_DEL";
const LINE_MENU: &str = "cp_Faremaster_MainMenu_1";
const BACK_TO_MENU: &str = "cp_Faremaster_UMenu_1";

const BOOTING: i64 = 0;
const MAIN_PAGE: i64 = 1;
const LOG_IN: i64 = 2;
const MENU: i64 = 3;
const STOPS: i64 = 4;
const ERROR: i64 = 900;

/// The Faremaster's variables.
#[derive(Debug, Clone)]
pub(super) struct Faremaster {
    pub(super) mode: VarId,
    route: VarId,
    busstop: VarId,
    line: Option<VarId>,
    menu: Option<VarId>,
    keypad: StrVarId,
}

fn keys() -> Vec<String> {
    let mut k: Vec<String> = (0..10).map(|d| format!("{DIGIT}{d}")).collect();
    k.extend([SCREEN, OK, DEL, LINE_MENU, BACK_TO_MENU].map(String::from));
    k
}

/// Whether the typing on the Faremaster is switched off (`OMSI_NO_FAREMASTER_TYPING`).
fn switched_off() -> bool {
    omsi_cfg::flags::OMSI_NO_FAREMASTER_TYPING.is_set()
}

impl Faremaster {
    /// The bus's Faremaster, when its scripts have one and it may be typed on: its keys are
    /// in the driver's reach (`operable`), or it is the player's duty.
    pub(super) fn learn(p: &Program, operable: &dyn Fn(&str) -> bool, duty: bool) -> Option<Faremaster> {
        if switched_off() {
            return None;
        }
        let keys = keys();
        if !keys.iter().all(|k| p.trigger(k).is_some()) || !(duty || keys.iter().all(|k| operable(k))) {
            return None;
        }
        Some(Faremaster {
            mode: p.var("Faremaster_Mode")?,
            route: p.var("Faremaster_RouteIndex")?,
            busstop: p.var("Faremaster_BusStop")?,
            line: p.var("IBIS_LinieKurs"),
            menu: p.var("Faremaster_Mainmenu_select"),
            keypad: p.str_var("Faremaster_Keypad")?,
        })
    }

    fn mode(&self, s: &Sim) -> i64 {
        s.var(Some(self.mode)).unwrap_or(0.0).round() as i64
    }

    fn keypad(&self, s: &Sim) -> String {
        s.state.str_vars.get(self.keypad as usize).cloned().unwrap_or_default()
    }

    /// Whether the Faremaster stands in its stops list on the target's route.
    pub(super) fn shows(&self, t: &Target, var: &dyn Fn(VarId) -> Option<f32>) -> bool {
        let is = |v: VarId, x: f32| var(v).is_some_and(|y| (y - x).abs() < 0.5);
        is(self.mode, STOPS as f32) && t.route_index.is_some_and(|r| is(self.route, r as f32)) && self.line.is_none_or(|l| is(l, t.line as f32))
    }

    /// Its stop counter put on the target's stop: the route typed starts it at the first stop,
    /// and a duty taken up mid-trip (the electrics back on after the standby) is further on.
    /// Its own "next stop" key announces every stop it passes, so the counter is set.
    pub(super) fn place_at_stop(&self, t: &Target, vars: &mut [f32]) {
        if t.route_index.is_none() {
            return;
        }
        if let Some(x) = vars.get_mut(self.busstop as usize) {
            *x = t.stop as f32;
        }
    }

    /// Clear the keypad and type `number`, checking the keypad shows it.
    fn type_number(&self, s: &mut Sim, number: &str) -> Result<(), String> {
        let k = self.keypad as usize;
        let changed = |a: &Sim, b: &Sim| a.state.str_vars.get(k) != b.state.str_vars.get(k);
        for _ in 0..8 {
            if self.keypad(s).is_empty() {
                break;
            }
            if !s.press_when(DEL, 1.0, &changed) {
                return Err(format!("DEL did not clear its keypad ({:?})", self.keypad(s)));
            }
        }
        for c in number.chars() {
            let key = format!("{DIGIT}{}", c.to_digit(10).unwrap_or(0));
            if !s.press_when(&key, 1.0, &changed) {
                return Err(format!("its keypad took no {c} after {:?} (mode {})", self.keypad(s), self.mode(s)));
            }
        }
        match self.keypad(s) {
            shown if shown == number => Ok(()),
            shown => Err(format!("its keypad shows {shown:?}, not {number}")),
        }
    }

    /// The plan for `t`, tried out on `s` (a copy of the bus's state).
    pub(super) fn plan(&self, u: &Unit, t: &Target, mut s: Sim) -> Result<Plan, String> {
        let (Some(route), Some(_)) = (t.route, t.route_index) else {
            return Err("the Faremaster takes a line and route, and the depot file has no route for the trip".into());
        };
        let number = format!("{:04}", t.line * 100 + route);
        if number.len() > 5 {
            return Err(format!("the Faremaster takes five digits, not {number}"));
        }
        let shown = |s: &Sim| self.shows(t, &|v| s.var(Some(v))) && met(u, t, s);
        let moved = |a: &Sim, b: &Sim| a.var(Some(self.mode)) != b.var(Some(self.mode));
        let mut steps: Vec<String> = Vec::new();
        if shown(&s) {
            steps.push("it already shows the duty".into());
        }
        let mut entered = false;
        for _ in 0..8 {
            if shown(&s) {
                break;
            }
            match self.mode(&s) {
                BOOTING => return Err("the Faremaster is not up (the electrics off, or still booting): it is typed once it has booted".into()),
                MAIN_PAGE => {
                    if !s.press_when(SCREEN, 2.0, &moved) {
                        return Err("a tap on its screen did not open the log-in".into());
                    }
                    steps.push("screen".into());
                }
                LOG_IN => {
                    self.type_number(&mut s, LOGIN)?;
                    if !s.press_when(OK, 1.0, &moved) || self.mode(&s) != MENU {
                        return Err(format!("the log-in was not taken (mode {})", self.mode(&s)));
                    }
                    steps.push(format!("log-in {LOGIN}"));
                }
                MENU if !entered => {
                    // (OK reads the line and route only with one of the first three entries of
                    // the menu chosen; the others read a destination code)
                    if let Some(m) = self.menu {
                        if !(0.5..3.5).contains(&s.var(Some(m)).unwrap_or(0.0)) {
                            s.press(LINE_MENU);
                            steps.push("menu 1".into());
                        }
                    }
                    self.type_number(&mut s, &number)?;
                    if !s.press_when(OK, 1.0, &moved) {
                        return Err(format!("OK after {number} did nothing"));
                    }
                    s.frames(0.5);
                    if self.mode(&s) == ERROR {
                        return Err(format!("the Faremaster refused route {number}"));
                    }
                    steps.push(format!("route {number}"));
                    entered = true;
                }
                ERROR => {
                    // (an error shown before: it goes back to the menu after 2 s)
                    let mut waited = 0.0;
                    while self.mode(&s) == ERROR && waited < 4.0 {
                        s.frames(0.25);
                        waited += 0.25;
                    }
                    if self.mode(&s) == ERROR {
                        return Err("the Faremaster stays on its error page".into());
                    }
                }
                _ if entered => break,
                // the stops list of another route, a page of its menu
                _ => {
                    if !s.press_when(BACK_TO_MENU, 2.0, &moved) {
                        return Err(format!("could not get back to its menu from mode {}", self.mode(&s)));
                    }
                    steps.push("back to the menu".into());
                }
            }
        }
        // (and the route held over frames of its own copy into the IBIS)
        s.frames(0.5);
        if !shown(&s) {
            let vars = [u.line, u.route, u.terminus].map(|v| s.var(v));
            return Err(format!("typed {}, but it is in mode {} on route {:?} (IBIS line/route/terminus {vars:?})", steps.join(", "), self.mode(&s), s.var(Some(self.route))));
        }
        Ok(Plan { length: s.t, summary: format!("Faremaster: {}", steps.join(", ")), presses: s.presses })
    }
}

/// Whether the bus's Faremaster has just booted (its mode from 0 to 1, `last` the mode of the
/// frame before): a cold bus switched on, or the electrics back after its standby, which
/// cleared the line it showed. The duty is then typed again. Its log-in cancelled (2 to 1) is
/// the driver's doing and left alone.
pub fn faremaster_came_up(v: &VehicleInstance, last: &mut Option<f32>) -> bool {
    let now = v.var("Faremaster_Mode");
    let before = std::mem::replace(last, now);
    let p = &v.ty.program;
    let is = |x: Option<f32>, m: i64| x.is_some_and(|x| (x - m as f32).abs() < 0.5);
    is(before, BOOTING) && is(now, MAIN_PAGE) && !switched_off() && keys().iter().all(|k| p.trigger(k).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A cut-down Faremaster.osc: its keys, its keypad macro, its route setting and the
    /// parts of its frame that move the mode, copy the route into the IBIS and turn round at
    /// the end of a route (a test trigger stands for the timetable moving on a stop).
    fn osc() -> String {
        let mut s = String::new();
        for d in 0..10 {
            s.push_str(&format!("{{trigger:cp_Faremaster_Keypad{d}}}\n\t{d} (M.L.Faremaster_Keypad)\n{{end}}\n"));
        }
        s.push_str(
            r#"
{trigger:cp_Faremaster_Mainklick}
	1 (S.L.Faremaster_Mainklick)
{end}
{trigger:cp_Faremaster_Keypad_OK}
	80 (M.L.Faremaster_Keypad)
{end}
{trigger:cp_Faremaster_Keypad_DEL}
	90 (M.L.Faremaster_Keypad)
{end}
{trigger:cp_Faremaster_MainMenu_1}
	1 (S.L.Faremaster_Mainmenu_select)
{end}
{trigger:cp_Faremaster_UMenu_1}
	3 (S.L.Faremaster_Mode)
{end}
{trigger:test_next_stop}
	1 (S.L.Fare_Weiterschaltung)
{end}

{init}
	0 (S.L.Faremaster_Mode)
	1 (S.L.Faremaster_Mainmenu_select)
	"" (S.$.Faremaster_Keypad)
	0 (S.L.Faremaster_BusStop)
	-1 (S.L.Faremaster_RouteIndex)
	1 (S.L.power)
{end}

{frame}
	(L.L.power)
	{if}
		0 (S.L.globaltimer)
		1 (S.L.ticketprinter_an)
	{else}
		(L.L.globaltimer) (L.S.Timegap) + (S.L.globaltimer) (C.L.ticketprinter_standby_sec) >=
		{if}
			0 (S.L.ticketprinter_an)
			0 (S.L.IBIS_LinieKurs) (S.L.IBIS_Route)
		{endif}
	{endif}
	(L.L.ticketprinter_an)
	{if}
		(L.L.Faremaster_Mode) !
		{if}
			(L.L.Faremaster_Boot_Timer) (L.S.Timegap) + (S.L.Faremaster_Boot_Timer) 25 (C.L.Faremaster_Boot_Time) * >
			{if}
				1 (S.L.Faremaster_Mode)
			{endif}
		{else}
			(L.L.Faremaster_RouteIndex) (S.L.IBIS_RouteIndex)
			(L.L.Faremaster_BusStop) (S.L.IBIS_busstop)
			(L.L.Fare_Weiterschaltung)
			{if}
				(L.L.Faremaster_BusStop) 1 + (L.L.Faremaster_BusStopCount) =
				{if}
					(L.L.IBIS_Route) s0
					1.5 <
					{if}
						2 s1
					{else}
						1 s1
					{endif}
					(L.L.IBIS_LinieKurs) 100 * l1 + (M.V.GetRouteIndex) 0 >=
					{if}
						1 (S.L.Faremaster_RouteDir)
						(L.L.IBIS_LinieKurs) 100 * l1 + (M.V.GetRouteIndex) (S.L.Faremaster_RouteIndex)
						(M.L.Faremaster_SetRoute)
						l1 (S.L.IBIS_Route)
					{endif}
				{else}
					(L.L.Faremaster_BusStop) 1 + (S.L.Faremaster_BusStop)
				{endif}
				0 (S.L.Fare_Weiterschaltung)
			{endif}
			(L.L.Faremaster_Mode) 1 =
			(L.L.Faremaster_Mainklick) &&
			{if}
				2 (S.L.Faremaster_Mode)
				0 (S.L.Faremaster_Mainklick)
			{endif}
			(L.L.Faremaster_Mode) 900 =
			{if}
				(L.L.Faremaster_Error_Timer) (L.S.Timegap) + (S.L.Faremaster_Error_Timer) 2 >
				{if}
					3 (S.L.Faremaster_Mode)
				{endif}
			{else}
				0 (S.L.Faremaster_Error_Timer)
			{endif}
		{endif}
	{else}
		0 (S.L.Faremaster_Boot_Timer) (S.L.Faremaster_Mode)
		1 (S.L.Faremaster_Mainmenu_select)
		"" (S.$.Faremaster_Keypad)
		0 (S.L.Faremaster_BusStop)
	{endif}
{end}

{macro:Faremaster_Keypad}
	s0

	l0 90 =
	{if}
		1 (L.$.Faremaster_Keypad) $cutEnd (S.$.Faremaster_Keypad)
	{endif}
	l0 80 =
	{if}
		(L.L.Faremaster_Mainmenu_select) 1 >= (L.L.Faremaster_Mainmenu_select) 3 <= &&
		{if}
			(L.L.Faremaster_Mode) 3 =
			(L.$.Faremaster_Keypad) $length 4 >= &&
			{if}
				(L.$.Faremaster_Keypad) $StrToFloat s0 (S.L.IBIS_Linie_Complex)
				l0 100 / trunc	s1 (S.L.IBIS_LinieKurs)
				l0 100 % 0 max s2 (S.L.IBIS_Route)
				l1 100 * l2 + (M.V.GetRouteIndex) (S.L.Faremaster_RouteIndex) 0 <
				{if}
					900 (S.L.Faremaster_Mode)
				{else}
					1 (S.L.Faremaster_RouteDir) (S.L.Faremaster_DestMode)
					(M.L.Faremaster_SetRoute)
					4 (S.L.Faremaster_Mode)
				{endif}
			{endif}
		{endif}
		(L.L.Faremaster_Mode) 2 =
		(L.$.Faremaster_Keypad) $StrToFloat 10 >= &&
		{if}
			(L.$.Faremaster_Keypad) (S.$.Faremaster_Login)
			"" (S.$.Faremaster_Keypad)
			3 (S.L.Faremaster_Mode)
		{endif}
	{endif}
	(L.L.Faremaster_Mainmenu_select) 1 >= (L.L.Faremaster_Mainmenu_select) 3 <= &&
	(L.L.Faremaster_Mode) 2 = ||
	{if}
		l0 10 <
		(L.$.Faremaster_Keypad) $length 4 <= &&
		{if}
			(L.$.Faremaster_Keypad) l0 $IntToStr $+ (S.$.Faremaster_Keypad)
		{endif}
	{endif}
{end}

{macro:Faremaster_SetRoute}
	(L.L.Faremaster_RouteIndex) (S.L.IBIS_RouteIndex) (M.V.GetRouteTerminusIndex) (S.L.IBIS_TerminusIndex) (M.V.GetTerminusCode) (S.L.IBIS_TerminusCode)
	(L.L.Faremaster_RouteIndex) (M.V.GetBusstopCount) (S.L.Faremaster_BusStopCount)
	0 (S.L.Faremaster_BusStop)
{end}
"#,
        );
        s
    }

    const VARS: &str = "Faremaster_Mode\nFaremaster_Mainklick\nFaremaster_Mainmenu_select\nFaremaster_RouteIndex\nFaremaster_BusStop\nFaremaster_BusStopCount\nFaremaster_Boot_Timer\nFaremaster_Error_Timer\nFaremaster_RouteDir\nFaremaster_DestMode\nFare_Weiterschaltung\nticketprinter_an\nglobaltimer\npower\nIBIS_LinieKurs\nIBIS_Route\nIBIS_Linie_Complex\nIBIS_RouteIndex\nIBIS_TerminusIndex\nIBIS_TerminusCode\nIBIS_busstop\n";
    const STRINGS: &str = "Faremaster_Keypad\nFaremaster_Login\n";
    const CONSTS: &str = "[const]\nFaremaster_Boot_Time\n1\n\n[const]\nticketprinter_standby_sec\n30\n";

    /// Line 156 both ways (four stops each), and line 5.
    fn hof() -> omsi_vehicle::Hof {
        let trip = |code: &str, route: &str| omsi_vehicle::hof::InfoTrip { code: code.into(), route: route.into(), ..Default::default() };
        let terminus = |code: i32, name: &str| omsi_vehicle::hof::Terminus { code, texture_id: name.into(), strings: vec![name.into()], ..Default::default() };
        let stops = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        omsi_vehicle::Hof {
            termini: vec![terminus(11, "Anfang"), terminus(12, "Ende"), terminus(13, "Xdorf")],
            info_trips: vec![trip("15601", "12"), trip("15602", "11"), trip("501", "13")],
            info_busstop_lists: vec![stops(&["A", "B", "C", "D"]), stops(&["D", "C", "B", "A"]), stops(&["A", "X"])],
            ..Default::default()
        }
    }

    fn bus() -> VehicleInstance {
        let mut v = crate::timetable_run::tests::script_test_vehicle_with_consts(&osc(), VARS, STRINGS, CONSTS);
        v.host.hof = Some(Arc::new(hof()));
        v
    }

    fn run(v: &mut VehicleInstance, secs: f32) {
        for _ in 0..(secs / STEP).round() as usize {
            v.host.clock.advance(STEP);
            let p = v.ty.program.clone();
            v.vm.run_frame(&p, &mut v.state, &mut v.host);
        }
    }

    fn target(line: u32, route: u32, route_index: i32, terminus_index: i32, stop: usize) -> Target {
        Target { line, route: Some(route), route_index: Some(route_index), terminus_index, stop, ..Default::default() }
    }

    /// Type `t` as the game does (the typist ticked before each frame); the outcome and the
    /// keys pressed.
    fn type_in(v: &mut VehicleInstance, t: Target, duty: bool) -> (Result<String, String>, Vec<String>) {
        let mut typist = Typist::new(v, t, &|_| false, false, duty);
        let keys = typist.plan.as_ref().map(|p| p.presses.iter().map(|p| p.key.clone()).collect()).unwrap_or_default();
        let mut waited = 0.0;
        while typist.tick(v, STEP) {
            run(v, STEP);
            waited += STEP;
            assert!(waited < 120.0, "the typing does not end");
        }
        (typist.outcome().cloned().unwrap(), keys)
    }

    fn var(v: &VehicleInstance, name: &str) -> f32 {
        v.var(name).unwrap()
    }

    fn booted() -> VehicleInstance {
        let mut v = bus();
        run(&mut v, 26.0);
        assert_eq!(var(&v, "Faremaster_Mode"), 1.0, "booted to its main page");
        v
    }

    /// Ahlheim 5, line 156 route 01 on the 18M EL 3D Main (2016 cockpit, no Faremaster keys):
    /// the screen, the log-in and 15601 are pressed, and the route the Faremaster copies
    /// into the IBIS every frame is the duty's.
    #[test]
    fn a_booted_faremaster_is_typed_through_its_screen_log_in_and_route() {
        let mut v = booted();
        let (outcome, keys) = type_in(&mut v, target(156, 1, 0, 1, 0), true);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(keys.first().map(String::as_str), Some(SCREEN));
        let typed: String = keys.iter().filter_map(|k| k.strip_prefix(DIGIT)).filter(|d| d.len() == 1).collect();
        assert_eq!(typed, "123415601");
        run(&mut v, 5.0);
        assert_eq!([var(&v, "Faremaster_Mode"), var(&v, "Faremaster_RouteIndex"), var(&v, "IBIS_RouteIndex"), var(&v, "IBIS_LinieKurs"), var(&v, "IBIS_Route")], [4.0, 0.0, 0.0, 156.0, 1.0]);
        assert_eq!(var(&v, "IBIS_TerminusIndex"), 1.0);
    }

    /// The next trip, typed from the stops list: back to the menu, the 15601 left in the
    /// keypad deleted, then 15602.
    #[test]
    fn the_next_trip_goes_back_to_the_menu_and_clears_the_keypad() {
        let mut v = booted();
        assert!(type_in(&mut v, target(156, 1, 0, 1, 0), true).0.is_ok());
        assert_eq!(v.str_var("Faremaster_Keypad"), "15601", "the keypad keeps the number");
        let (outcome, keys) = type_in(&mut v, target(156, 2, 1, 0, 0), true);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(keys.first().map(String::as_str), Some(BACK_TO_MENU));
        assert_eq!(keys.iter().filter(|k| *k == DEL).count(), 5);
        run(&mut v, 1.0);
        assert_eq!([var(&v, "Faremaster_Mode"), var(&v, "IBIS_RouteIndex"), var(&v, "IBIS_Route")], [4.0, 1.0, 2.0]);
    }

    /// OK takes four digits or more: line 5 route 01 is typed 0501.
    #[test]
    fn a_line_under_ten_is_typed_with_a_leading_zero() {
        let mut v = booted();
        let (outcome, keys) = type_in(&mut v, target(5, 1, 2, 2, 0), true);
        assert!(outcome.is_ok(), "{outcome:?}");
        let last: Vec<&str> = keys[keys.len().saturating_sub(5)..].iter().map(String::as_str).collect();
        let want = [format!("{DIGIT}0"), format!("{DIGIT}5"), format!("{DIGIT}0"), format!("{DIGIT}1"), OK.to_string()];
        assert!(last.iter().eq(want.iter().map(String::as_str).collect::<Vec<_>>().iter()), "{keys:?}");
        assert_eq!(var(&v, "IBIS_RouteIndex"), 2.0);
    }

    /// A route the Faremaster refuses (its error page) is not pressed on the bus at all; nor
    /// is anything while it boots, or on a bus whose driver could not reach its keys outside
    /// the duty.
    #[test]
    fn nothing_is_pressed_where_the_faremaster_cannot_take_the_route() {
        let mut v = booted();
        let (outcome, keys) = type_in(&mut v, target(156, 9, 0, 1, 0), true);
        assert!(outcome.as_ref().is_err_and(|e| e.contains("refused route 15609")), "{outcome:?}");
        assert!(keys.is_empty());
        assert_eq!(var(&v, "Faremaster_Mode"), 1.0, "still on its main page");

        let mut cold = bus();
        run(&mut cold, 2.0);
        let (outcome, _) = type_in(&mut cold, target(156, 1, 0, 1, 0), true);
        assert!(outcome.as_ref().is_err_and(|e| e.contains("not up")), "{outcome:?}");

        let (outcome, _) = type_in(&mut v, target(156, 1, 0, 1, 0), false);
        assert!(outcome.as_ref().is_err_and(|e| e.contains("no way to type")), "keys out of reach, not the duty: {outcome:?}");
        assert_eq!(var(&v, "Faremaster_Mode"), 1.0);
    }

    /// At the end of 15601 the Faremaster turns round to 15602 by itself: the duty's next trip,
    /// 15602, is not typed again.
    #[test]
    fn the_faremasters_own_turnaround_is_not_typed_again() {
        let mut v = booted();
        assert!(type_in(&mut v, target(156, 1, 0, 1, 0), true).0.is_ok());
        for _ in 0..4 {
            v.trigger("test_next_stop");
            run(&mut v, 0.5);
        }
        assert_eq!([var(&v, "Faremaster_RouteIndex"), var(&v, "Faremaster_BusStop"), var(&v, "IBIS_Route")], [1.0, 0.0, 2.0], "turned round");
        let (outcome, keys) = type_in(&mut v, target(156, 2, 1, 0, 0), true);
        assert!(outcome.as_ref().is_ok_and(|o| o.contains("already shows")), "{outcome:?}");
        assert!(keys.is_empty(), "{keys:?}");
    }

    /// The electrics off past the standby: the Faremaster forgets the line and boots again
    /// when they come back. The game sees it come up once, types the duty again and leaves the
    /// stop counter on the duty's stop.
    #[test]
    fn a_faremaster_booted_again_is_typed_again_at_the_duty_stop() {
        let mut v = booted();
        let mut last = None;
        assert!(type_in(&mut v, target(156, 1, 0, 1, 0), true).0.is_ok());
        v.set_var("power", 0.0);
        let mut came_up = 0;
        for _ in 0..(31.0 / STEP) as usize {
            run(&mut v, STEP);
            came_up += faremaster_came_up(&v, &mut last) as usize;
        }
        assert_eq!([var(&v, "Faremaster_Mode"), var(&v, "IBIS_LinieKurs")], [0.0, 0.0], "in its standby");
        v.set_var("power", 1.0);
        for _ in 0..(30.0 / STEP) as usize {
            run(&mut v, STEP);
            came_up += faremaster_came_up(&v, &mut last) as usize;
        }
        assert_eq!(came_up, 1);
        let (outcome, _) = type_in(&mut v, target(156, 1, 0, 1, 2), true);
        assert!(outcome.is_ok(), "{outcome:?}");
        run(&mut v, 1.0);
        assert_eq!([var(&v, "Faremaster_Mode"), var(&v, "Faremaster_BusStop"), var(&v, "IBIS_busstop"), var(&v, "IBIS_LinieKurs")], [4.0, 2.0, 2.0, 156.0]);
    }

    /// A bus without a Faremaster is left to the search for its keys.
    #[test]
    fn a_bus_without_a_faremaster_is_not_taken_for_one() {
        let mut v = crate::timetable_run::tests::script_test_vehicle("{trigger:cp_Faremaster_Mainklick}\n{end}\n", "Faremaster_Mode\n", "");
        assert!(Faremaster::learn(&v.ty.program, &|_| true, true).is_none());
        v.set_var("Faremaster_Mode", 1.0);
        let mut last = Some(0.0);
        assert!(!faremaster_came_up(&v, &mut last));
    }
}

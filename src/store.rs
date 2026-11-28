//! Local history for simulated flights. Database work runs off the async executor.
use crate::domain::Observation;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);
#[derive(Serialize)]
pub struct Flight {
    pub id: String,
    pub callsign: String,
    pub source: String,
    pub tick: u64,
    pub observation: Observation,
    pub assigned_heading_deg: Option<u16>,
    pub assigned_altitude_ft: Option<u16>,
    pub flight_plan: Option<crate::flight_plan::FlightPlan>,
}
#[derive(Serialize)]
pub struct FlightEvent {
    pub sequence: i64,
    pub tick: u64,
    pub kind: String,
    pub details: serde_json::Value,
}
#[derive(Clone)]
pub struct DepartureTiming {
    pub arrival_taxi_enabled: bool,
    pub landing_enabled: bool,
    pub circuit_enabled: bool,
    pub seconds_per_tick: u64,
    pub release_tick: u64,
    pub ready_tick: u64,
    pub ground_route: Option<serde_json::Value>,
}
impl Store {
    pub async fn open(path: &Path) -> anyhow::Result<Self> {
        let path = path.to_owned();
        tokio::task::spawn_blocking(move || -> anyhow::Result<Self> {
            let conn = Connection::open(path)?;
            conn.busy_timeout(Duration::from_secs(5))?;
            conn.pragma_update(None, "foreign_keys", "ON")?;
            let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
            anyhow::ensure!(version <= 5, "unsupported flight database version {version}");
            if version == 0 {
                conn.execute_batch("BEGIN IMMEDIATE;
                    CREATE TABLE flights (id TEXT PRIMARY KEY, callsign TEXT NOT NULL, source TEXT NOT NULL CHECK(source = 'simulation'), tick INTEGER NOT NULL, observation TEXT NOT NULL, assigned_heading INTEGER);
                    CREATE TABLE flight_events (sequence INTEGER PRIMARY KEY AUTOINCREMENT, flight_id TEXT NOT NULL REFERENCES flights(id), tick INTEGER NOT NULL, kind TEXT NOT NULL, details TEXT NOT NULL);
                    CREATE INDEX flight_events_by_flight ON flight_events(flight_id, sequence);
                    PRAGMA user_version = 1; COMMIT;")?;
            }
            if version <= 1 {
                conn.execute_batch("BEGIN IMMEDIATE; ALTER TABLE flights ADD COLUMN assigned_altitude_ft INTEGER; PRAGMA user_version = 2; COMMIT;")?;
            }
            if version <= 2 {
                conn.execute_batch("BEGIN IMMEDIATE;
                    CREATE TABLE ground_decisions (id TEXT PRIMARY KEY, flight_id TEXT NOT NULL REFERENCES flights(id), route_id TEXT NOT NULL, action TEXT NOT NULL, status TEXT NOT NULL, tick INTEGER NOT NULL, details TEXT NOT NULL);
                    CREATE INDEX ground_decisions_by_flight ON ground_decisions(flight_id);
                    PRAGMA user_version = 3; COMMIT;")?;
            }
            if version <= 3 {
                conn.execute_batch("BEGIN IMMEDIATE; ALTER TABLE flights ADD COLUMN flight_plan TEXT; PRAGMA user_version = 4; COMMIT;")?;
            }
            if version <= 4 {
                conn.execute_batch("BEGIN IMMEDIATE; ALTER TABLE ground_decisions RENAME TO movement_decisions; PRAGMA user_version = 5; COMMIT;")?;
            }
            Ok(Self(Arc::new(Mutex::new(conn))))
        }).await?
    }
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let conn = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = conn
                .lock()
                .map_err(|_| anyhow::anyhow!("flight database lock poisoned"))?;
            f(&mut conn)
        })
        .await?
    }
    pub async fn create(
        &self,
        id: &str,
        observation: &Observation,
        plan: Option<crate::scenario::PlannedArrival>,
    ) -> anyhow::Result<()> {
        let id = id.to_owned();
        let obs = observation.clone();
        self.run(move |conn| {
            let tx = conn.transaction()?;
            tx.execute("INSERT INTO flights(id,callsign,source,tick,observation,assigned_heading) VALUES (?1, ?2, 'simulation', 0, ?3, NULL)", params![id, obs.callsign, serde_json::to_string(&obs)?])?;
            tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,0,'flight_created',?2)", params![id, serde_json::json!({"source":"simulation","origin":plan.map(|p|p.origin),"scheduled_local":plan.map(|p|p.scheduled_local),"basis":if plan.is_some() { "fictional plan inspired by PDX October 2025 BTS aggregate" } else { "scripted runway departure" }}).to_string()])?;
            tx.commit()?; Ok(())
        }).await
    }
    pub async fn create_departure(
        &self,
        id: &str,
        observation: &Observation,
        pilot_id: &str,
        trajectory: crate::departure::TrajectorySource,
        timing: DepartureTiming,
    ) -> anyhow::Result<crate::flight_plan::FlightPlan> {
        let mut plan =
            crate::flight_plan::FlightPlan::departure(id, &observation.callsign, &timing);
        if plan.departure_stand.as_deref() == Some("C12")
            && matches!(trajectory, crate::departure::TrajectorySource::Scripted)
        {
            let route: shadow_tower::air_route::AirRouteSpec =
                serde_json::from_str(include_str!("../config/kpdx-local-circuit.json"))?;
            route.validate()?;
            plan.airborne_route = Some(route);
            plan.execution_scope = "Departure only. The fictional circuit is a route proposal; return movement, approach, landing and arrival taxi are not implemented.".into();
        }
        anyhow::ensure!(
            !plan.circuit_enabled || plan.airborne_route.is_some(),
            "circuit execution requires scripted C12 departure"
        );
        if plan.circuit_enabled {
            plan.execution_scope = "Scripted departure and rounded fictional circuit to return entry. Simulation pauses before approach; no approach, landing or arrival taxi authorization.".into();
        }
        if timing.landing_enabled {
            anyhow::ensure!(plan.circuit_enabled, "landing requires circuit execution");
            plan.landing_plan = Some(crate::landing::Plan::for_route(
                plan.airborne_route.as_ref().expect("validated circuit"),
            )?);
            plan.execution_scope = "Scripted departure, circuit, and separately cleared approach, landing and rollout. Stops on runway 10L; runway exit and arrival taxi are not implemented.".into();
        }
        if timing.arrival_taxi_enabled {
            let landing = plan
                .landing_plan
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("arrival taxi requires landing execution"))?;
            let arrival = crate::arrival_taxi::Plan::load()?;
            let start = arrival.exit.waypoints[0];
            landing.stop = crate::landing::Point {
                latitude_deg: start.latitude_deg,
                longitude_deg: start.longitude_deg,
                altitude_m_msl: 10.0,
            };
            landing.id.push_str("-a4-exit");
            landing.source="Fictional approach and rollout; touchdown at 15%, stop at 50% of configured 10L before mapped A4 exit. Stop is pinned to the arrival-taxi route start. No aircraft performance validation.".into();
            plan.arrival_taxi = Some(arrival);
            plan.execution_scope="Scripted departure, circuit, separately cleared landing and separately cleared A4 exit/taxi to C12. Runway remains occupied until the configured exit release marker.".into();
        }
        let id = id.to_owned();
        let obs = observation.clone();
        let pilot_id = pilot_id.to_owned();
        self.run(move |conn| {
            let tx=conn.transaction()?;
            tx.execute("INSERT INTO flights(id,callsign,source,tick,observation,assigned_heading) VALUES (?1,?2,'simulation',0,?3,NULL)",params![id,obs.callsign,serde_json::to_string(&obs)?])?;
            tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,0,'flight_created',?2)",params![id,serde_json::json!({"source":"simulation","basis":"simulated runway departure","pilot_id":pilot_id,"trajectory":trajectory,"seconds_per_tick":timing.seconds_per_tick,"release_tick":timing.release_tick,"ready_tick":if timing.ready_tick==u64::MAX {None} else {Some(timing.ready_tick)},"ground_clearance_required":timing.ready_tick==u64::MAX,"ground_route":timing.ground_route}).to_string()])?;
            tx.execute("UPDATE flights SET flight_plan=?1 WHERE id=?2",params![serde_json::to_string(&plan)?,id])?;
            tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,0,'flight_plan_created',?2)",params![id,serde_json::to_string(&plan)?])?;
            tx.commit()?; Ok(plan)
        }).await
    }
    pub async fn departure_tick(
        &self,
        id: &str,
        tick: u64,
        observation: &Observation,
        phase: Option<&str>,
        runway_occupied: bool,
        occupancy_changed: bool,
    ) -> anyhow::Result<()> {
        let id = id.to_owned();
        let obs = observation.clone();
        let phase = phase.map(str::to_owned);
        self.run(move |conn| {
            let tx=conn.transaction()?;
            anyhow::ensure!(tx.execute("UPDATE flights SET tick=?2,observation=?3 WHERE id=?1",params![id,tick,serde_json::to_string(&obs)?])? == 1,"flight not found");
            if let Some(phase)=phase {
                tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,?2,'departure_phase',?3)",params![id,tick,serde_json::json!({"phase":phase}).to_string()])?;
            }
            if occupancy_changed {
                tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,?2,'runway_occupancy',?3)",params![id,tick,serde_json::json!({"runway":"10L","occupied":runway_occupied,"source":"simulation"}).to_string()])?;
            }
            tx.commit()?; Ok(())
        }).await
    }
    pub async fn simulation_tick(
        &self,
        tick: u64,
        checkpoints: Vec<(String, Observation, Option<u16>, Option<u16>)>,
        ended: Vec<String>,
        spawned: Option<(String, Observation, crate::scenario::PlannedArrival)>,
    ) -> anyhow::Result<()> {
        self.run(move |conn| {
            let tx=conn.transaction()?;
            for id in ended {
                tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,?2,'observation_window_ended',?3)", params![id,tick,serde_json::json!({"reason":"scenario window ended; landing not simulated"}).to_string()])?;
            }
            if let Some((id, obs, plan)) = spawned {
                tx.execute("INSERT INTO flights(id,callsign,source,tick,observation,assigned_heading) VALUES (?1,?2,'simulation',?3,?4,NULL)",params![id,obs.callsign,tick,serde_json::to_string(&obs)?])?;
                tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,?2,'flight_created',?3)",params![id,tick,serde_json::json!({"source":"simulation","origin":plan.origin,"scheduled_local":plan.scheduled_local,"basis":"fictional plan inspired by PDX October 2025 BTS aggregate"}).to_string()])?;
            }
            for (id, obs, heading, altitude) in checkpoints {
                anyhow::ensure!(tx.execute("UPDATE flights SET tick=?2,observation=?3,assigned_heading=?4,assigned_altitude_ft=?5 WHERE id=?1",params![id,tick,serde_json::to_string(&obs)?,heading,altitude])? == 1,"flight not found");
            }
            tx.commit()?; Ok(())
        }).await
    }
    #[cfg(test)]
    pub async fn checkpoint(
        &self,
        id: &str,
        tick: u64,
        observation: &Observation,
        heading: Option<u16>,
    ) -> anyhow::Result<()> {
        self.simulation_tick(
            tick,
            vec![(id.to_owned(), observation.clone(), heading, None)],
            vec![],
            None,
        )
        .await
    }
    pub async fn event(
        &self,
        id: &str,
        tick: u64,
        kind: &str,
        details: serde_json::Value,
        heading: Option<u16>,
        altitude: Option<u16>,
    ) -> anyhow::Result<()> {
        let id = id.to_owned();
        let kind = kind.to_owned();
        self.run(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,?2,?3,?4)",
                params![id, tick, kind, details.to_string()],
            )?;
            if let Some(heading) = heading {
                anyhow::ensure!(
                    tx.execute(
                        "UPDATE flights SET assigned_heading=?2 WHERE id=?1",
                        params![id, heading]
                    )? == 1,
                    "flight not found"
                );
            }
            if let Some(altitude) = altitude {
                anyhow::ensure!(
                    tx.execute(
                        "UPDATE flights SET assigned_altitude_ft=?2 WHERE id=?1",
                        params![id, altitude]
                    )? == 1,
                    "flight not found"
                );
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }
    /// Update a decision and append its audit event atomically. Movement is
    /// committed by the caller only after this transaction succeeds.
    pub async fn clearance_decision(
        &self,
        decision: &crate::clearance::Decision,
        tick: u64,
        status: &str,
        result: serde_json::Value,
    ) -> anyhow::Result<()> {
        let decision = decision.clone();
        let status = status.to_owned();
        self.run(move |conn| {
            let tx=conn.transaction()?;
            let previous:Option<(String,String)>=tx.query_row("SELECT status,details FROM movement_decisions WHERE id=?1",[&decision.id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let allowed=match (previous.as_ref().map(|p|p.0.as_str()),status.as_str()) {
                (None,"requested") => true,
                (Some("requested"),"issued"|"held"|"rejected"|"cancelled") => true,
                (Some("issued"),"read_back"|"rejected"|"cancelled") => true,
                (Some("read_back"),"accepted"|"rejected"|"cancelled") => true,
                _ => false,
            };
            anyhow::ensure!(allowed && previous.as_ref().is_none_or(|p|serde_json::from_str::<serde_json::Value>(&p.1).is_ok_and(|v|v["decision"]==serde_json::to_value(&decision).expect("serializable decision"))),"invalid or duplicate ground decision transition");
            let details=serde_json::json!({"decision":decision,"status":status,"result":result});
            tx.execute("INSERT INTO movement_decisions(id,flight_id,route_id,action,status,tick,details) VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(id) DO UPDATE SET status=excluded.status,tick=excluded.tick,details=excluded.details",params![decision.id,decision.flight_id,decision.route_id,serde_json::to_string(&decision.action)?,status,tick,details.to_string()])?;
            tx.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES (?1,?2,?3,?4)",params![decision.flight_id,tick,format!("{}_decision_{status}",match decision.action {crate::clearance::Action::Land=>"landing",crate::clearance::Action::TaxiIn=>"arrival_taxi",_=>"ground"}),details.to_string()])?;
            tx.commit()?;Ok(())
        }).await
    }
    pub async fn list(&self) -> anyhow::Result<Vec<Flight>> {
        self.run(|conn| {
            let mut stmt=conn.prepare("SELECT id,callsign,source,tick,observation,assigned_heading,assigned_altitude_ft,flight_plan FROM flights ORDER BY rowid DESC LIMIT 200")?;
            let rows=stmt.query_map([],|r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,u64>(3)?,r.get::<_,String>(4)?,r.get::<_,Option<u16>>(5)?,r.get::<_,Option<u16>>(6)?,r.get::<_,Option<String>>(7)?)))?;
            let mut flights=Vec::new();
            for row in rows { let (id,callsign,source,tick,obs,heading,altitude,plan)=row?; flights.push(Flight{id,callsign,source,tick,observation:serde_json::from_str(&obs)?,assigned_heading_deg:heading,assigned_altitude_ft:altitude,flight_plan:plan.map(|p|serde_json::from_str(&p)).transpose()?}); }
            Ok(flights)
        }).await
    }
    pub async fn departure_progress(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<crate::flight_plan::Progress>> {
        let id = id.to_owned();
        self.run(move |conn| {
            if conn.query_row("SELECT 1 FROM flights WHERE id=?1", [&id], |_| Ok(())).optional()?.is_none() { return Ok(None); }
            let mut stmt = conn.prepare("SELECT tick,details FROM flight_events WHERE flight_id=?1 AND kind='departure_phase' ORDER BY sequence")?;
            let rows = stmt.query_map([id], |r| Ok((r.get::<_,u64>(0)?, r.get::<_,String>(1)?)))?;
            let mut progress = crate::flight_plan::Progress::default();
            for row in rows {
                let (tick, details) = row?;
                let details: serde_json::Value = serde_json::from_str(&details)?;
                if let Some(phase) = details["phase"].as_str() { progress.observe(tick, phase); }
            }
            Ok(Some(progress))
        }).await
    }
    pub async fn events(&self, id: &str) -> anyhow::Result<Option<Vec<FlightEvent>>> {
        let id = id.to_owned();
        self.run(move |conn| {
            if conn.query_row("SELECT 1 FROM flights WHERE id=?1", [&id], |_| Ok(())).optional()?.is_none() { return Ok(None); }
            let mut stmt=conn.prepare("SELECT sequence,tick,kind,details FROM flight_events WHERE flight_id=?1 ORDER BY sequence LIMIT 1000")?;
            let rows=stmt.query_map([id], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,u64>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?)))?;
            let mut events=Vec::new(); for row in rows { let (sequence,tick,kind,details)=row?; events.push(FlightEvent {sequence,tick,kind,details:serde_json::from_str(&details)?}); } Ok(Some(events))
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn departure_trajectory_is_persisted_with_flight_creation() {
        use crate::departure::TrajectorySource;
        let path = std::env::temp_dir().join(format!(
            "shadow-provenance-{}.sqlite3",
            uuid::Uuid::new_v4()
        ));
        let obs = crate::simulation::Arrival::new().observation().clone();
        let store = Store::open(&path).await.unwrap();
        store
            .create_departure(
                "openap",
                &obs,
                "pilot",
                TrajectorySource::Openap {
                    requested_aircraft: "a320".into(),
                    resolved_aircraft: "a320".into(),
                },
                DepartureTiming {
                    arrival_taxi_enabled: false,
                    landing_enabled: false,
                    circuit_enabled: false,
                    seconds_per_tick: 15,
                    release_tick: 0,
                    ready_tick: 0,
                    ground_route: None,
                },
            )
            .await
            .unwrap();
        store
            .create_departure(
                "scripted",
                &obs,
                "pilot-2",
                TrajectorySource::Scripted,
                DepartureTiming {
                    arrival_taxi_enabled: false,
                    landing_enabled: false,
                    circuit_enabled: false,
                    seconds_per_tick: 1,
                    release_tick: 0,
                    ready_tick: 0,
                    ground_route: None,
                },
            )
            .await
            .unwrap();
        store
            .departure_tick("scripted", 5, &obs, Some("taxiing"), false, false)
            .await
            .unwrap();
        store
            .departure_tick("scripted", 20, &obs, Some("takeoff roll"), true, true)
            .await
            .unwrap();
        drop(store);
        let reopened = Store::open(&path).await.unwrap();
        let progress = reopened
            .departure_progress("scripted")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(progress.taxi_started_tick, Some(5));
        assert_eq!(progress.takeoff_roll_started_tick, Some(20));
        assert_eq!(progress.pushback_started_tick, None);
        assert!(reopened
            .departure_progress("missing")
            .await
            .unwrap()
            .is_none());
        let plans = reopened.list().await.unwrap();
        let plan = plans
            .iter()
            .find(|f| f.id == "openap")
            .unwrap()
            .flight_plan
            .as_ref()
            .unwrap();
        assert_eq!(plan.flight_id, "openap");
        assert_eq!(plan.callsign, obs.callsign);
        assert_eq!(plan.departure_airport, "KPDX");
        assert_eq!(plan.destination_airport, "KPDX");
        assert_eq!(plan.seconds_per_tick, 15);
        assert_eq!(plan.departure_stand, None);
        assert_ne!(
            plan.id,
            plans
                .iter()
                .find(|f| f.id == "scripted")
                .unwrap()
                .flight_plan
                .as_ref()
                .unwrap()
                .id
        );
        let openap = reopened.events("openap").await.unwrap().unwrap();
        assert_eq!(openap[1].kind, "flight_plan_created");
        assert_eq!(openap[1].details, serde_json::to_value(plan).unwrap());
        assert_eq!(
            openap[0].details["trajectory"],
            serde_json::json!({"kind":"openap", "requested_aircraft":"a320", "resolved_aircraft":"a320"})
        );
        assert_eq!(openap[0].details["seconds_per_tick"], 15);
        let scripted = reopened.events("scripted").await.unwrap().unwrap();
        assert_eq!(
            scripted[0].details["trajectory"],
            serde_json::json!({"kind":"scripted"})
        );
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn persists_flight_checkpoints_and_ordered_events() {
        let path =
            std::env::temp_dir().join(format!("shadow-flight-{}.sqlite3", uuid::Uuid::new_v4()));
        let mut arrival = crate::simulation::Arrival::new();
        let store = Store::open(&path).await.unwrap();
        store
            .create("flight-1", arrival.observation(), None)
            .await
            .unwrap();
        assert!(store
            .create("flight-1", arrival.observation(), None)
            .await
            .is_err());
        assert!(store
            .event(
                "missing",
                0,
                "heading_assigned",
                serde_json::json!({}),
                Some(90),
                None
            )
            .await
            .is_err());
        store
            .event(
                "flight-1",
                0,
                "heading_assigned",
                serde_json::json!({"heading_deg_true":300}),
                Some(300),
                None,
            )
            .await
            .unwrap();
        arrival.set_heading(300);
        let observation = arrival.step(1);
        store
            .checkpoint("flight-1", 1, &observation, arrival.target_heading())
            .await
            .unwrap();
        drop(store);
        let store = Store::open(&path).await.unwrap();
        let flights = store.list().await.unwrap();
        assert_eq!(flights.len(), 1);
        assert_eq!(flights[0].id, "flight-1");
        assert_eq!(flights[0].tick, 1);
        assert_eq!(flights[0].observation, observation);
        assert_eq!(flights[0].assigned_heading_deg, Some(300));
        let events = store.events("flight-1").await.unwrap().unwrap();
        assert_eq!(
            events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
            ["flight_created", "heading_assigned"]
        );
        assert!(events[0].sequence < events[1].sequence);
        assert!(store.events("missing").await.unwrap().is_none());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    #[tokio::test]
    async fn upgrades_v4_decisions_and_preserves_transition_history() {
        let path = std::env::temp_dir().join(format!("shadow-v4-{}.sqlite3", uuid::Uuid::new_v4()));
        let store = Store::open(&path).await.unwrap();
        store
            .create("f", crate::simulation::Arrival::new().observation(), None)
            .await
            .unwrap();
        let decision = crate::clearance::Decision {
            version: 1,
            id: "d".into(),
            flight_id: "f".into(),
            pilot_id: "p".into(),
            flight_plan_id: "fp".into(),
            flight_plan_revision: 1,
            route_id: "r".into(),
            action: crate::clearance::Action::Pushback,
            requested_tick: 0,
            controller: "model".into(),
        };
        store
            .clearance_decision(&decision, 0, "requested", serde_json::json!({}))
            .await
            .unwrap();
        store
            .clearance_decision(&decision, 1, "issued", serde_json::json!({}))
            .await
            .unwrap();
        drop(store);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "ALTER TABLE movement_decisions RENAME TO ground_decisions; PRAGMA user_version=4;",
        )
        .unwrap();
        drop(conn);
        let store = Store::open(&path).await.unwrap();
        store
            .clearance_decision(&decision, 2, "read_back", serde_json::json!({}))
            .await
            .unwrap();
        store
            .clearance_decision(&decision, 3, "accepted", serde_json::json!({}))
            .await
            .unwrap();
        assert!(store
            .clearance_decision(&decision, 4, "accepted", serde_json::json!({}))
            .await
            .is_err());
        let events = store.events("f").await.unwrap().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind.starts_with("ground_decision_"))
                .count(),
            4
        );
        drop(store);
        std::fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn upgrades_existing_v1_database_without_losing_history() {
        let path = std::env::temp_dir().join(format!("shadow-v1-{}.sqlite3", uuid::Uuid::new_v4()));
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE flights (id TEXT PRIMARY KEY,callsign TEXT NOT NULL,source TEXT NOT NULL,tick INTEGER NOT NULL,observation TEXT NOT NULL,assigned_heading INTEGER); CREATE TABLE flight_events (sequence INTEGER PRIMARY KEY AUTOINCREMENT,flight_id TEXT NOT NULL REFERENCES flights(id),tick INTEGER NOT NULL,kind TEXT NOT NULL,details TEXT NOT NULL); PRAGMA user_version=1;").unwrap();
        let obs = serde_json::to_string(crate::simulation::Arrival::new().observation()).unwrap();
        conn.execute(
            "INSERT INTO flights VALUES ('old','CASCADE21','simulation',0,?1,270)",
            [obs],
        )
        .unwrap();
        conn.execute("INSERT INTO flight_events(flight_id,tick,kind,details) VALUES ('old',0,'flight_created','{}')",[]).unwrap();
        drop(conn);
        let store = Store::open(&path).await.unwrap();
        let flights = store.list().await.unwrap();
        assert_eq!(flights[0].id, "old");
        assert_eq!(flights[0].assigned_heading_deg, Some(270));
        assert_eq!(flights[0].assigned_altitude_ft, None);
        assert!(flights[0].flight_plan.is_none());
        assert_eq!(store.events("old").await.unwrap().unwrap().len(), 1);
        drop(store);
        std::fs::remove_file(path).unwrap();
    }
}

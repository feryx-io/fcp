from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageSnmpAlarmViewDataItem")



@_attrs_define
class PageSnmpAlarmViewDataItem:
    """ An alarm in the table (`docs/SNMP.md` §2.1).

        Attributes:
            id (int):
            alarm_id (str): `<raise trap>/<what>`: what a manager pairs a raise and clear by.
            trap (str):
            severity (str):
            text (str):
            node_id (str):
            service_kind (str):
            host (str):
            region (str):
            site_id (str):
            raised_at (str):
            changed_at (str):
            flapping (bool): Raised and cleared too often: held raised until it stays clear.
            acknowledged_note (str):
            tenant_id (None | str | Unset):
            cleared_at (None | str | Unset):
            clear_pending_since (None | str | Unset):
            acknowledged_at (None | str | Unset): Acknowledged on the page: a note, never a trap. A raise at another
                severity takes it away.
            acknowledged_by (None | str | Unset):
     """

    id: int
    alarm_id: str
    trap: str
    severity: str
    text: str
    node_id: str
    service_kind: str
    host: str
    region: str
    site_id: str
    raised_at: str
    changed_at: str
    flapping: bool
    acknowledged_note: str
    tenant_id: None | str | Unset = UNSET
    cleared_at: None | str | Unset = UNSET
    clear_pending_since: None | str | Unset = UNSET
    acknowledged_at: None | str | Unset = UNSET
    acknowledged_by: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        alarm_id = self.alarm_id

        trap = self.trap

        severity = self.severity

        text = self.text

        node_id = self.node_id

        service_kind = self.service_kind

        host = self.host

        region = self.region

        site_id = self.site_id

        raised_at = self.raised_at

        changed_at = self.changed_at

        flapping = self.flapping

        acknowledged_note = self.acknowledged_note

        tenant_id: None | str | Unset
        if isinstance(self.tenant_id, Unset):
            tenant_id = UNSET
        else:
            tenant_id = self.tenant_id

        cleared_at: None | str | Unset
        if isinstance(self.cleared_at, Unset):
            cleared_at = UNSET
        else:
            cleared_at = self.cleared_at

        clear_pending_since: None | str | Unset
        if isinstance(self.clear_pending_since, Unset):
            clear_pending_since = UNSET
        else:
            clear_pending_since = self.clear_pending_since

        acknowledged_at: None | str | Unset
        if isinstance(self.acknowledged_at, Unset):
            acknowledged_at = UNSET
        else:
            acknowledged_at = self.acknowledged_at

        acknowledged_by: None | str | Unset
        if isinstance(self.acknowledged_by, Unset):
            acknowledged_by = UNSET
        else:
            acknowledged_by = self.acknowledged_by


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "alarm_id": alarm_id,
            "trap": trap,
            "severity": severity,
            "text": text,
            "node_id": node_id,
            "service_kind": service_kind,
            "host": host,
            "region": region,
            "site_id": site_id,
            "raised_at": raised_at,
            "changed_at": changed_at,
            "flapping": flapping,
            "acknowledged_note": acknowledged_note,
        })
        if tenant_id is not UNSET:
            field_dict["tenant_id"] = tenant_id
        if cleared_at is not UNSET:
            field_dict["cleared_at"] = cleared_at
        if clear_pending_since is not UNSET:
            field_dict["clear_pending_since"] = clear_pending_since
        if acknowledged_at is not UNSET:
            field_dict["acknowledged_at"] = acknowledged_at
        if acknowledged_by is not UNSET:
            field_dict["acknowledged_by"] = acknowledged_by

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        alarm_id = d.pop("alarm_id")

        trap = d.pop("trap")

        severity = d.pop("severity")

        text = d.pop("text")

        node_id = d.pop("node_id")

        service_kind = d.pop("service_kind")

        host = d.pop("host")

        region = d.pop("region")

        site_id = d.pop("site_id")

        raised_at = d.pop("raised_at")

        changed_at = d.pop("changed_at")

        flapping = d.pop("flapping")

        acknowledged_note = d.pop("acknowledged_note")

        def _parse_tenant_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        tenant_id = _parse_tenant_id(d.pop("tenant_id", UNSET))


        def _parse_cleared_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        cleared_at = _parse_cleared_at(d.pop("cleared_at", UNSET))


        def _parse_clear_pending_since(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        clear_pending_since = _parse_clear_pending_since(d.pop("clear_pending_since", UNSET))


        def _parse_acknowledged_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        acknowledged_at = _parse_acknowledged_at(d.pop("acknowledged_at", UNSET))


        def _parse_acknowledged_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        acknowledged_by = _parse_acknowledged_by(d.pop("acknowledged_by", UNSET))


        page_snmp_alarm_view_data_item = cls(
            id=id,
            alarm_id=alarm_id,
            trap=trap,
            severity=severity,
            text=text,
            node_id=node_id,
            service_kind=service_kind,
            host=host,
            region=region,
            site_id=site_id,
            raised_at=raised_at,
            changed_at=changed_at,
            flapping=flapping,
            acknowledged_note=acknowledged_note,
            tenant_id=tenant_id,
            cleared_at=cleared_at,
            clear_pending_since=clear_pending_since,
            acknowledged_at=acknowledged_at,
            acknowledged_by=acknowledged_by,
        )


        page_snmp_alarm_view_data_item.additional_properties = d
        return page_snmp_alarm_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties

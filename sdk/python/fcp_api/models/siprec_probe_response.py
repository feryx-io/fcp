from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="SiprecProbeResponse")



@_attrs_define
class SiprecProbeResponse:
    """ One node's last OPTIONS to a recording server.

        Attributes:
            node_id (str):
            up (bool): It answered, with any status.
            checked_at (datetime.datetime):
            since (datetime.datetime): When it last went up or down, as the node saw it.
            stale (bool): Not checked for three minutes: the node may be gone, or no longer
                record to SIPREC.
            status (int | None | Unset):
            latency_ms (int | None | Unset):
            error (None | str | Unset): Why it is down.
     """

    node_id: str
    up: bool
    checked_at: datetime.datetime
    since: datetime.datetime
    stale: bool
    status: int | None | Unset = UNSET
    latency_ms: int | None | Unset = UNSET
    error: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        node_id = self.node_id

        up = self.up

        checked_at = self.checked_at.isoformat()

        since = self.since.isoformat()

        stale = self.stale

        status: int | None | Unset
        if isinstance(self.status, Unset):
            status = UNSET
        else:
            status = self.status

        latency_ms: int | None | Unset
        if isinstance(self.latency_ms, Unset):
            latency_ms = UNSET
        else:
            latency_ms = self.latency_ms

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "node_id": node_id,
            "up": up,
            "checked_at": checked_at,
            "since": since,
            "stale": stale,
        })
        if status is not UNSET:
            field_dict["status"] = status
        if latency_ms is not UNSET:
            field_dict["latency_ms"] = latency_ms
        if error is not UNSET:
            field_dict["error"] = error

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        node_id = d.pop("node_id")

        up = d.pop("up")

        checked_at = datetime.datetime.fromisoformat(d.pop("checked_at"))




        since = datetime.datetime.fromisoformat(d.pop("since"))




        stale = d.pop("stale")

        def _parse_status(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        status = _parse_status(d.pop("status", UNSET))


        def _parse_latency_ms(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        latency_ms = _parse_latency_ms(d.pop("latency_ms", UNSET))


        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        siprec_probe_response = cls(
            node_id=node_id,
            up=up,
            checked_at=checked_at,
            since=since,
            stale=stale,
            status=status,
            latency_ms=latency_ms,
            error=error,
        )


        siprec_probe_response.additional_properties = d
        return siprec_probe_response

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

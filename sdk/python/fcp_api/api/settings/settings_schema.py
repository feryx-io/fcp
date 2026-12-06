from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.settings_schema_view import SettingsSchemaView
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    *,
    service: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["service"] = service


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/system/settings/schema",
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SettingsSchemaView:
    if response.status_code == 200:
        response_200 = SettingsSchemaView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SettingsSchemaView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> Response[ErrorResponse | SettingsSchemaView]:
    """ GET /system/settings/schema — every service's keys: scope, layers,
    apply, secret, description, JSON Schema.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSchemaView]
     """


    kwargs = _get_kwargs(
        service=service,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> ErrorResponse | SettingsSchemaView | None:
    """ GET /system/settings/schema — every service's keys: scope, layers,
    apply, secret, description, JSON Schema.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSchemaView
     """


    return sync_detailed(
        client=client,
service=service,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> Response[ErrorResponse | SettingsSchemaView]:
    """ GET /system/settings/schema — every service's keys: scope, layers,
    apply, secret, description, JSON Schema.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSchemaView]
     """


    kwargs = _get_kwargs(
        service=service,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> ErrorResponse | SettingsSchemaView | None:
    """ GET /system/settings/schema — every service's keys: scope, layers,
    apply, secret, description, JSON Schema.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSchemaView
     """


    return (await asyncio_detailed(
        client=client,
service=service,

    )).parsed
